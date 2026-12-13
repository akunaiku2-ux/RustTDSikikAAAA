package app.tgcloud.drive.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.tgcloud.drive.bridge.CoreBridge
import kotlinx.coroutines.launch

/**
 * Which channel uploads go to.
 *
 * The ids come from Telegram; nothing here invents one. The three states are
 * deliberately distinct, because an empty list and a failed call look identical
 * if the screen only branches on `isEmpty()`:
 *
 * * `NotAsked` — nothing has been requested yet (do not show "no channels")
 * * `Failed`   — Telegram refused or the network died (show why)
 * * `Loaded`   — a real list, possibly empty (show that it is genuinely empty)
 */
sealed interface ChannelListState {
    data object NotAsked : ChannelListState
    data class Failed(val reason: String) : ChannelListState
    data class Loaded(val titles: List<String>) : ChannelListState
}

@Composable
fun ChannelPickerScreen(
    modifier: Modifier = Modifier,
    onBack: () -> Unit = {},
    onChosen: (title: String, channelId: Long, accessHash: Long) -> Unit = { _, _, _ -> },
) {
    var state by remember { mutableStateOf<ChannelListState>(ChannelListState.NotAsked) }
    var busy by remember { mutableStateOf(false) }
    var channels by remember { mutableStateOf(listOf<ChannelRow>()) }
    val scope = rememberCoroutineScope()

    fun load() {
        if (busy) return
        busy = true
        scope.launch {
            val result = CoreBridge.listChannels()
            result.fold(
                onSuccess = { list ->
                    channels = list.map { ChannelRow(it.title, it.channelId, it.accessHash) }
                    state = ChannelListState.Loaded(channels.map { it.title })
                },
                onFailure = { t ->
                    state = ChannelListState.Failed(
                        // One sentence, and never the raw RPC name: the user
                        // cannot act on "CHANNEL_PRIVATE".
                        describeListFailure(t.message)
                    )
                },
            )
            busy = false
        }
    }

    LaunchedEffect(Unit) { load() }

    Column(
        modifier = modifier.fillMaxSize().padding(24.dp).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("Choose a channel", style = MaterialTheme.typography.headlineSmall)

        when (val s = state) {
            ChannelListState.NotAsked -> Text(
                "Asking Telegram which channels you can post to…",
                style = MaterialTheme.typography.bodyMedium,
            )
            is ChannelListState.Failed -> Text(
                s.reason,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.error,
            )
            is ChannelListState.Loaded -> {
                if (s.titles.isEmpty()) {
                    Text(
                        "Telegram returned no channels. Uploads need a channel you " +
                            "are a member of — join or create one in Telegram first.",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                } else {
                    Text(
                        "${s.titles.size} channel(s) available:",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        }

        channels.forEach { row ->
            Button(
                onClick = { onChosen(row.title, row.channelId, row.accessHash) },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(row.title)
            }
        }

        if (state is ChannelListState.Failed) {
            Button(onClick = { load() }, modifier = Modifier.fillMaxWidth()) {
                Text(if (busy) "Retrying…" else "Try again")
            }
        }

        Button(onClick = onBack, modifier = Modifier.fillMaxWidth()) {
            Text("Back")
        }
    }
}

/** A channel as the picker needs it: what to show, and what to post to. */
data class ChannelRow(val title: String, val channelId: Long, val accessHash: Long)

/**
 * One sentence for a failed channel listing.
 *
 * Kept pure so it can be tested on the JVM. Raw RPC identifiers must never reach
 * the user: "CHANNEL_PRIVATE" is not something a person can act on.
 */
internal fun describeListFailure(raw: String?): String {
    val msg = raw.orEmpty()
    return when {
        msg.isBlank() -> "Telegram did not answer. Check the connection and try again."
        msg.contains("FLOOD", true) -> "Telegram is rate-limiting this account. Wait a minute."
        msg.contains("AUTH", true) -> "The session is no longer authorized. Sign in again."
        msg.contains("NETWORK", true) || msg.contains("timeout", true) ->
            "The network dropped while asking Telegram. Try again."
        else -> "Telegram refused the request. Try again in a moment."
    }
}
