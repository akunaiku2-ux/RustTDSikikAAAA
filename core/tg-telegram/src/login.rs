//! Login flow: phone → code → optional 2FA, over grammers.
//!
//! Split on purpose, like [`crate::live`]:
//!
//! * **Pure logic** — [`validate_phone`], [`normalize_code`],
//!   [`LoginNext`] and [`login_error_kind`]. These encode every rule the UI
//!   depends on (what counts as a phone number, what a code looks like, which
//!   failures are retryable) and are unit-tested with no network.
//! * **The adapter** — [`LoginSession`], which drives grammers'
//!   `request_login_code` / `sign_in` / `check_password`.
//!
//! Live Telegram is never touched by CI: the adapter compiles for
//! `aarch64-linux-android` (that is verified), and a real code/password round
//! trip is a device test (`docs/DEVICE_TEST_PLAN.md` row 1).
//!
//! Secrets discipline: the phone number is not a secret, but the login code and
//! the 2FA password are. Neither is stored, logged, or included in error
//! messages produced here — only the *shape* of the failure is reported.

use crate::invocation::{classify_transport, TransportFailure};
use crate::ErrorKind;

/// Where the caller is in the login flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginNext {
    /// The code was accepted and the account is signed in.
    Done,
    /// Telegram wants the 2FA password; the hint (if any) is safe to display.
    PasswordRequired,
    /// Telegram wants the code first (nothing else can proceed).
    CodeRequired,
}

/// Reason a login step failed, already mapped onto the retry vocabulary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginFailure {
    pub kind: ErrorKind,
    pub message: String,
    /// Seconds to wait when `kind == ErrorKind::RateLimit`.
    pub retry_after_secs: Option<u64>,
}

impl LoginFailure {
    /// A failure the caller caused (bad input), not the server.
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Permanent,
            message: message.into(),
            retry_after_secs: None,
        }
    }

    /// Wrong or expired login code.
    pub fn invalid_code() -> Self {
        Self {
            kind: ErrorKind::Permanent,
            message: "login code did not match; request a new one if it expired".into(),
            retry_after_secs: None,
        }
    }

    /// Wrong 2FA password.
    pub fn invalid_password() -> Self {
        Self {
            kind: ErrorKind::Auth,
            message: "two-factor password was rejected".into(),
            retry_after_secs: None,
        }
    }

    /// Telegram refused to create a new account from a third-party app.
    pub fn sign_up_required() -> Self {
        Self {
            kind: ErrorKind::Permanent,
            message: "this number has no Telegram account; create it in the official app first"
                .into(),
            retry_after_secs: None,
        }
    }

    /// Any other RPC failure.
    pub fn from_rpc(code: i32, name: &str, value: Option<u32>) -> Self {
        let c = crate::classify_rpc(&crate::RpcFailure::new(code, name.to_string(), value));
        Self {
            kind: c.kind,
            message: c.message,
            retry_after_secs: c.retry_after_secs,
        }
    }
}

/// Validate and canonicalise a phone number.
///
/// Telegram wants **international** format. We accept the shapes users actually
/// type (spaces, dashes, parentheses, a leading `00`) and normalise to
/// `+<digits>`, but we do **not** guess a country code: a number with no
/// leading `+`/`00` is rejected with a message telling the user what to fix.
pub fn validate_phone(raw: &str) -> Result<String, LoginFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LoginFailure::invalid_argument("phone number is empty"));
    }
    let has_plus = trimmed.starts_with('+');
    let has_idd = trimmed.starts_with("00");
    // Strip formatting characters people paste from contact lists.
    let mut digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if !has_plus && !has_idd {
        return Err(LoginFailure::invalid_argument(
            "phone number must start with '+' and the country code (e.g. +31 6 1234 5678)",
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_digit() || "+-() .".contains(c))
    {
        return Err(LoginFailure::invalid_argument(
            "phone number contains characters that are not digits, spaces or +-()",
        ));
    }
    // `00` is the ITU international prefix; it is notation, not a country code.
    // Consuming it here is what makes `0062…` and `+62…` the same number —
    // keeping it produced `+0062…`, a 16-digit string that is not a phone
    // number at all.
    if has_idd {
        digits = digits.strip_prefix("00").unwrap_or(&digits).to_string();
    }
    // E.164 allows 15 digits total; Telegram numbers are shorter than that.
    if digits.len() < 6 || digits.len() > 15 {
        return Err(LoginFailure::invalid_argument(
            "phone number must contain between 6 and 15 digits",
        ));
    }
    Ok(format!("+{digits}"))
}

/// Trim a login code to the digits Telegram uses.
///
/// Telegram codes are 5–6 digits today. We accept what users paste (spaces,
/// dashes) and reject anything that is not 5–7 digits, so a pasted phone number
/// or a stale code fails *before* a network round trip.
pub fn normalize_code(raw: &str) -> Result<String, LoginFailure> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let nothing_else = raw
        .chars()
        .all(|c| c.is_ascii_digit() || c == ' ' || c == '-');
    if !nothing_else {
        return Err(LoginFailure::invalid_argument(
            "login code must contain digits only",
        ));
    }
    if !(5..=7).contains(&digits.len()) {
        return Err(LoginFailure::invalid_argument(
            "login code must be 5 to 7 digits",
        ));
    }
    Ok(digits)
}

/// Reject an empty 2FA password before it is hashed and sent.
///
/// The password itself is *not* validated for strength here: Telegram accepts
/// whatever the user set. An empty string is rejected because it can only be a
/// UI bug (the field was not committed).
pub fn validate_password(password: &str) -> Result<(), LoginFailure> {
    if password.is_empty() {
        return Err(LoginFailure::invalid_argument(
            "two-factor password is empty",
        ));
    }
    Ok(())
}

/// Map a transport failure onto the retry vocabulary.
pub fn login_error_kind(failure: TransportFailure) -> ErrorKind {
    classify_transport(failure).kind
}

/// Live login driver: owns a client and the login token between steps.
///
/// Step order is enforced by the type: [`request_code`](Self::request_code)
/// must run before [`submit_code`](Self::submit_code), and a password step can
/// only follow a `PasswordRequired` answer. Calling out of order is a
/// [`LoginFailure`], not a panic.
pub struct LoginSession {
    client: grammers_client::Client,
    /// Token kept between the two steps; dropped on success.
    pending: Option<PendingLogin>,
    /// Kept for `check_password` on the 2FA step.
    password_token: Option<grammers_client::client::PasswordToken>,
}

/// What must survive between "code sent" and "code submitted".
///
/// The phone number is deliberately **not** kept: grammers' `LoginToken`
/// already carries it, and duplicating it here would add a second copy of user
/// data with no reader.
struct PendingLogin {
    token: grammers_client::client::LoginToken,
}

impl LoginSession {
    /// Start a login over an already-built client.
    ///
    /// The caller keeps ownership of the `SenderPoolRunner`; dropping it aborts
    /// the flow, which is the shutdown path we want explicit.
    pub fn new(client: grammers_client::Client) -> Self {
        Self {
            client,
            pending: None,
            password_token: None,
        }
    }

    /// True when the session already holds an authorisation (no login needed).
    pub async fn is_authorized(&self) -> Result<bool, LoginFailure> {
        match self.client.is_authorized().await {
            Ok(v) => Ok(v),
            Err(e) => Err(invocation_failure(&e)),
        }
    }

    /// Step 1: validate the number and ask Telegram to send a code.
    pub async fn request_code(
        &mut self,
        raw_phone: &str,
        api_hash: &str,
    ) -> Result<(), LoginFailure> {
        let phone = validate_phone(raw_phone)?;
        if api_hash.trim().is_empty() {
            return Err(LoginFailure::invalid_argument("api_hash is not configured"));
        }
        self.password_token = None;
        match self.client.request_login_code(&phone, api_hash).await {
            Ok(token) => {
                self.pending = Some(PendingLogin { token });
                Ok(())
            }
            Err(e) => Err(invocation_failure(&e)),
        }
    }

    /// Step 2: submit the code.
    ///
    /// Returns [`LoginNext::PasswordRequired`] when 2FA is enabled (the hint is
    /// surfaced via [`password_hint`](Self::password_hint)), or
    /// [`LoginNext::Done`] when the account is signed in.
    pub async fn submit_code(
        &mut self,
        raw_code: &str,
    ) -> Result<(LoginNext, Option<grammers_client::peer::User>), LoginFailure> {
        use grammers_client::client::SignInError;
        let code = normalize_code(raw_code)?;
        let pending = self
            .pending
            .as_ref()
            .ok_or_else(|| LoginFailure::invalid_argument("request a login code first"))?;
        match self.client.sign_in(&pending.token, &code).await {
            Ok(user) => {
                self.pending = None;
                Ok((LoginNext::Done, Some(user)))
            }
            Err(SignInError::PasswordRequired(token)) => {
                self.password_token = Some(token);
                Ok((LoginNext::PasswordRequired, None))
            }
            Err(SignInError::InvalidCode) => Err(LoginFailure::invalid_code()),
            Err(SignInError::SignUpRequired) => Err(LoginFailure::sign_up_required()),
            Err(SignInError::InvalidPassword(_)) => Err(LoginFailure::invalid_password()),
            Err(SignInError::Other(e)) => Err(invocation_failure(&e)),
        }
    }

    /// Hint Telegram attached to the 2FA prompt (may be absent).
    pub fn password_hint(&self) -> Option<String> {
        self.password_token
            .as_ref()
            .and_then(|t| t.hint().map(str::to_owned))
    }

    /// Step 3: submit the 2FA password.
    pub async fn submit_password(
        &mut self,
        password: &str,
    ) -> Result<(LoginNext, Option<grammers_client::peer::User>), LoginFailure> {
        use grammers_client::client::SignInError;
        validate_password(password)?;
        let token = self
            .password_token
            .take()
            .ok_or_else(|| LoginFailure::invalid_argument("no password step is pending"))?;
        match self.client.check_password(token, password).await {
            Ok(user) => {
                self.pending = None;
                Ok((LoginNext::Done, Some(user)))
            }
            Err(SignInError::InvalidPassword(token)) => {
                // Keep the fresh token: Telegram rotates the SRP salts after a
                // failed attempt, so retrying with the old one cannot work.
                self.password_token = Some(token);
                Err(LoginFailure::invalid_password())
            }
            Err(SignInError::PasswordRequired(token)) => {
                self.password_token = Some(token);
                Err(LoginFailure::invalid_password())
            }
            Err(SignInError::Other(e)) => Err(invocation_failure(&e)),
            Err(e) => Err(LoginFailure {
                kind: ErrorKind::Permanent,
                message: format!("sign-in failed: {e}"),
                retry_after_secs: None,
            }),
        }
    }

    /// The client, for caller-owned follow-up calls (dialogs, uploads).
    pub fn client(&self) -> &grammers_client::Client {
        &self.client
    }
}

/// Convert a grammers `InvocationError` without leaking request contents.
fn invocation_failure(e: &grammers_client::sender::InvocationError) -> LoginFailure {
    use grammers_client::sender::InvocationError as Inv;
    match e {
        Inv::Rpc(rpc) => LoginFailure::from_rpc(rpc.code, &rpc.name, rpc.value),
        Inv::Io(err) => {
            let f = classify_transport(TransportFailure::Io);
            LoginFailure {
                kind: f.kind,
                // The io error text is ours (connection-level), never request
                // contents; it is the one detail that helps a user fix Wi-Fi.
                message: format!("{}: {err}", f.message),
                retry_after_secs: None,
            }
        }
        Inv::Transport(_) => LoginFailure {
            kind: ErrorKind::Transient,
            message: "connection to Telegram failed; will retry".into(),
            retry_after_secs: None,
        },
        Inv::Dropped(_) => LoginFailure {
            kind: ErrorKind::Transient,
            message: "request was dropped by the network layer; will retry".into(),
            retry_after_secs: None,
        },
        Inv::InvalidDc => LoginFailure {
            kind: ErrorKind::Auth,
            message: "Telegram asked for a data centre this session cannot use".into(),
            retry_after_secs: None,
        },
        Inv::Authentication(_) => LoginFailure {
            kind: ErrorKind::Auth,
            message: "Telegram rejected the session; sign in again".into(),
            retry_after_secs: None,
        },
        Inv::Deserialize(msg) => LoginFailure {
            kind: ErrorKind::Permanent,
            message: format!("Telegram sent a response we could not read: {msg}"),
            retry_after_secs: None,
        },
        Inv::Session(err) => LoginFailure {
            kind: ErrorKind::Auth,
            message: format!("session storage failed: {err}"),
            retry_after_secs: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn international_numbers_are_canonicalised() {
        assert_eq!(validate_phone("+31 6 1234 5678").unwrap(), "+31612345678");
        assert_eq!(
            validate_phone("  +62 (812) 3456-7890 ").unwrap(),
            "+6281234567890"
        );
        // 00 is the ITU international prefix: it must be consumed, not kept, so
        // the result is identical to the `+` form.
        assert_eq!(
            validate_phone("0062 812 3456 7890").unwrap(),
            "+6281234567890"
        );
        assert_eq!(
            validate_phone("0062 812 3456 7890").unwrap(),
            validate_phone("+62 812 3456 7890").unwrap()
        );
    }

    #[test]
    fn a_number_without_country_code_is_rejected_with_instructions() {
        match validate_phone("812 3456 7890") {
            Err(f) => {
                assert_eq!(f.kind, ErrorKind::Permanent);
                assert!(f.message.contains("'+'"), "{}", f.message);
            }
            Ok(v) => panic!("accepted a national number as {v}"),
        }
        assert!(validate_phone("   ").is_err());
        assert!(validate_phone("+12").is_err(), "too short");
        assert!(validate_phone("+1234567890123456").is_err(), "16 digits");
        assert!(validate_phone("+31 6 abc 5678").is_err(), "letters");
    }

    #[test]
    fn codes_are_trimmed_but_never_guessed() {
        assert_eq!(normalize_code("12345").unwrap(), "12345");
        assert_eq!(normalize_code(" 123 456 ").unwrap(), "123456");
        assert_eq!(normalize_code("123-456").unwrap(), "123456");
        assert!(normalize_code("1234").is_err(), "too short");
        assert!(normalize_code("12345678").is_err(), "too long");
        assert!(normalize_code("12a456").is_err(), "letters");
    }

    #[test]
    fn an_empty_password_is_a_ui_bug_not_a_login_attempt() {
        assert!(validate_password("").is_err());
        assert!(validate_password("hunter2").is_ok());
        // Whitespace is a legitimate password character, not "empty".
        assert!(validate_password(" ").is_ok());
    }

    #[test]
    fn failures_never_carry_the_code_or_password() {
        // Every constructor used on the code/password paths builds a fixed
        // message; assert none of them interpolate caller input.
        let cases = [
            LoginFailure::invalid_code(),
            LoginFailure::invalid_password(),
            LoginFailure::sign_up_required(),
        ];
        for f in cases {
            assert!(
                !f.message.contains("123456") && !f.message.contains("hunter2"),
                "{}",
                f.message
            );
            assert!(!f.message.is_empty());
        }
    }

    #[test]
    fn rpc_failures_keep_their_retry_classification() {
        let flood = LoginFailure::from_rpc(420, "FLOOD_WAIT", Some(30));
        assert_eq!(flood.kind, ErrorKind::RateLimit);
        assert_eq!(flood.retry_after_secs, Some(30));

        let auth = LoginFailure::from_rpc(401, "AUTH_KEY_UNREGISTERED", None);
        assert_eq!(auth.kind, ErrorKind::Auth);
    }
}
