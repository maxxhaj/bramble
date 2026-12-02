package dev.bramble.app

import android.app.Activity
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/** Mission control on a phone: what each agent needs, newest first (v28 Inbox). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun InboxScreen() {
    Page {
        Head("inbox", if (Link.serverVersion < 28) "needs server v28+" else "${Link.inbox.size} items") {
            if (Link.inbox.isNotEmpty()) Key("clear", icon = "trash", why = "nothing to clear") {
                Link.msg("InboxDismiss", JSONObject().put("id", 0))
            }
        }
        if (Link.serverVersion in 1..27) { Note("this vm runs an older bramble; update it for the inbox", icon = "circle-alert"); return@Page }
        if (Link.inbox.isEmpty()) { Note("nothing waiting. agents that need you show up here", icon = "check"); return@Page }
        for (it in Link.inbox) InboxCard(it)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun InboxCard(it: JSONObject) {
    val id = it.optLong("id")
    val kind = it.str("kind")
    var text by remember(id) { mutableStateOf("") }
    val col = when (kind) { "NeedsYou" -> H.ACCENT; "Failed", "Limit" -> H.RED; "Done" -> H.GREEN; else -> H.MUTED }
    Panel(title = it.str("title").ifEmpty { kind }, sub = listOfNotNull(it.str("tmux").ifEmpty { null }, ago(it.optLong("ts"))).joinToString("  ·  ")) {
        Row(verticalAlignment = Alignment.CenterVertically) { Pip(col); androidx.compose.foundation.layout.Spacer(Modifier.width(8.dp)); Label(kind, color = col) }
        val body = it.str("body").lines().filter { l -> l.isNotBlank() }.takeLast(8).joinToString("\n")
        if (body.isNotEmpty()) T(body, H.FAINT, 11.sp, maxLines = 8)
        val opts = it.optJSONArray("options")
        if (opts != null && opts.length() > 0) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (i in 0 until opts.length()) {
                val o = opts.getString(i)
                Key(o.take(40), primary = i == 0) { reply(id, o.substringBefore('.').trim()) }
            }
        }
        if (kind == "NeedsYou") Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Field(text, { s -> text = s }, "reply to the agent", Modifier.weight(1f))
            Key("send", icon = "send", enabled = text.isNotBlank(), why = "type a reply first") { reply(id, text.trim()); text = "" }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val t = it.str("tmux")
            if (t.isNotEmpty()) Key("open", icon = "external-link") { Link.attach(t); Nav.tab = Tab.Live }
            Key("dismiss", icon = "x") { Link.msg("InboxDismiss", JSONObject().put("id", id)) }
        }
    }
}

private fun reply(id: Long, text: String) {
    Link.msg("InboxReply", JSONObject().put("id", id).put("text", text))
    Link.say("sent")
}

/** Settings: phone push through UnifiedPush (ntfy app), quiet hours, test. */
@Composable
fun PushPanel() {
    val ctx = LocalContext.current
    var on by remember { mutableStateOf(Push.on(ctx)) }
    var done by remember { mutableStateOf(Push.prefs(ctx).getBoolean("done", false)) }
    val endpoint = Push.prefs(ctx).getString("endpoint", "") ?: ""
    Panel(title = "phone push", sub = if (!on) "off" else if (endpoint.isEmpty()) "waiting for the distributor" else endpoint.substringAfter("://").substringBefore('/')) {
        T("needs a UnifiedPush distributor app (ntfy). messages are encrypted end to end; answer agents from the notification", H.FAINT, 11.sp, maxLines = 3)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Key(if (on) "push: on" else "push: off", primary = on, icon = "zap", enabled = Link.serverVersion >= 30 || on, why = "this vm needs bramble v30+") {
                if (on) { Push.disable(ctx); on = false }
                else (ctx as? Activity)?.let { a -> Push.enable(a) { msg -> on = Push.on(ctx); Link.say(msg) } }
            }
            Key(if (done) "done: on" else "done: off", primary = done, needsVm = false) {
                done = !done; Push.prefs(ctx).edit().putBoolean("done", done).apply(); Push.sync(ctx)
            }
            Key("test", icon = "send", enabled = on && endpoint.isNotEmpty(), why = "turn push on first") { Link.unit("TestPush") }
        }
    }
}
