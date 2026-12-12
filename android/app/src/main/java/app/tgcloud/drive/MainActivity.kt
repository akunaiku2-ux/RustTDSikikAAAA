package app.tgcloud.drive

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tgcloud.drive.bridge.CoreBridge
import app.tgcloud.drive.bridge.ffi.CoreStatus
import app.tgcloud.drive.ui.LoginScreen
import app.tgcloud.drive.ui.TgCloudTheme

/**
 * Single activity (see docs/ARCHITECTURE.md §11.2). UI is thin: Compose +
 * Material 3 Expressive. Business logic lives in the Rust core.
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // Point the core at this app's private database before any UI reads
        // status; the session count comes from there, not from Kotlin state.
        CoreBridge.initialize(applicationContext)
        setContent {
            TgCloudTheme {
                Scaffold(modifier = Modifier.fillMaxSize()) { innerPadding ->
                    // F5: the login screen is the entry point. Home stays
                    // reachable for core diagnostics until the flow is wired
                    // to the live client (docs/STATUS.md, F5).
                    LoginScreen(modifier = Modifier.padding(innerPadding))
                }
            }
        }
    }
}

/**
 * Home screen: proves end-to-end wiring of Compose → CoreBridge → UniFFI →
 * Rust and reports the real status of the native core.
 *
 * Everything shown here comes back from Rust; Compose only formats it. When
 * the core cannot be reached the screen says so instead of pretending.
 */
@Composable
fun HomeScreen(modifier: Modifier = Modifier) {
    var status by remember { mutableStateOf<CoreStatus?>(null) }
    var probed by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        status = CoreBridge.coreStatus()
        probed = true
    }

    Column(
        modifier = modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        Text(
            text = stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineLarge
        )
        Text(
            text = stringResource(R.string.bootstrap_notice),
            style = MaterialTheme.typography.bodyMedium
        )
        Text(
            text = coreStatusLine(status, probed),
            style = MaterialTheme.typography.labelLarge
        )
    }
}

/**
 * One line describing the core. Kept as a pure function so unit tests can
 * assert the wording without a running device (see CoreStatusTextTest).
 *
 * ABI mismatch between the bridge constant and Rust is called out explicitly:
 * it means the APK was built from mismatched sources, which must never ship.
 */
internal fun coreStatusLine(status: CoreStatus?, probed: Boolean): String {
    if (!probed) return "Rust core: probing…"
    if (status == null) {
        val why = CoreBridge.loadError
        return if (why.isNullOrBlank()) {
            "Rust core: unavailable"
        } else {
            "Rust core: unavailable ($why)"
        }
    }
    // UniFFI maps Rust `u32` to Kotlin `UInt`; compare as Long so the check
    // holds regardless of the mapped width.
    val abi = if (status.bridgeVersion.toLong() == CoreBridge.BRIDGE_VERSION.toLong()) {
        "bridge v${status.bridgeVersion}"
    } else {
        "BRIDGE MISMATCH: app v${CoreBridge.BRIDGE_VERSION}, core v${status.bridgeVersion}"
    }
    val arch = if (status.arm64) "arm64" else "non-arm64"
    return "Rust core: ready — ${status.coreVersion} · $arch · $abi · " +
        "${status.storedSessions} session(s)"
}
