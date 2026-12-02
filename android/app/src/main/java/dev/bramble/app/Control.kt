package dev.bramble.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/**
 * Mission control on the phone: what happened while you were away (v29
 * Since), what it cost (v28 Usage), and rewind points of the agent you
 * pick (v28 Checkpoints).
 */
@Composable
fun ControlScreen() {
    val ctx = LocalContext.current
    val prefs = ctx.getSharedPreferences("bramble", 0)
    // "away since" = the last time this screen was looked at (default: 8 h)
    val since = remember { prefs.getLong("controlSeen", System.currentTimeMillis() / 1000 - 8 * 3600) }
    DisposableEffect(Link.up, Link.serverVersion) {
        if (Link.up && Link.serverVersion >= 29) Link.msg("Since", JSONObject().put("ts", since))
        if (Link.up && Link.serverVersion >= 28) Link.msg("WatchUsage", true)
        onDispose {
            if (Link.up && Link.serverVersion >= 28) Link.msg("WatchUsage", false)
            prefs.edit().putLong("controlSeen", System.currentTimeMillis() / 1000).apply()
        }
    }
    Page {
        Head("control", "since ${ago(since)}")
        if (Link.serverVersion in 1..28) { Note("this vm runs an older bramble; update it for mission control", icon = "circle-alert"); return@Page }
        SincePanel()
        UsagePanel()
        CheckpointsPanel()
    }
}

private fun dollars(x: Double) = if (x >= 100) "$%.0f".format(x) else "$%.2f".format(x)

@Composable
private fun SincePanel() {
    val s = Link.last["Since"]
    val items = s?.optJSONArray("items").objs()
    Panel(title = "while you were away", sub = if (s == null) "loading" else "${items.size} agents") {
        if (s == null) { T("asking the vm…", H.FAINT, 11.sp); return@Panel }
        if (items.isEmpty()) { T("nothing ran", H.FAINT, 11.sp); return@Panel }
        for (it in items) {
            val st = it.str("state")
            val pip = when (st) { "NeedsYou" -> H.ACCENT; "Working" -> H.AMBER; "Idle" -> H.GREEN; else -> H.MUTED }
            Row1(
                it.str("tmux"),
                sub = listOf(
                    "${it.optInt("turns")} turns · ${it.optInt("files")} files · ${dollars(it.optDouble("usd", 0.0))}",
                    it.str("last_prompt").lines().firstOrNull()?.take(80) ?: "",
                ).filter { l -> l.isNotEmpty() }.joinToString("\n"),
                pip = pip, trailing = st.lowercase(), trailingColor = pip,
            ) { Link.attach(it.str("tmux")); Nav.go(Tab.Live) }
        }
    }
}

@Composable
private fun UsagePanel() {
    val u = Link.last["Usage"]
    Panel(title = "usage", sub = u?.let { "updated ${ago(it.optLong("ts"))}" } ?: "loading") {
        if (u == null) { T("reading transcripts…", H.FAINT, 11.sp); return@Panel }
        for (a in u.optJSONArray("accounts").objs()) {
            val lim = a.optLong("limited_until", 0)
            Row1(
                Link.label(a.str("id")),
                sub = "5h ${dollars(a.optDouble("usd_5h", 0.0))} · 7d ${dollars(a.optDouble("usd_7d", 0.0))}" +
                    (a.optLong("window_ends", 0).takeIf { it > 0 }?.let { " · window ends ${clock(it)}" } ?: ""),
                icon = "bot",
                trailing = if (lim > System.currentTimeMillis() / 1000) "limited to ${clock(lim)}" else "",
                trailingColor = H.RED,
            )
        }
        val ss = u.optJSONArray("sessions").objs().sortedByDescending { it.optDouble("usd", 0.0) }.take(8)
        if (ss.isNotEmpty()) Label("sessions")
        for (s in ss) Row1(
            s.str("name"),
            sub = "${s.str("model").removePrefix("claude-")} · ctx ${human(s.optLong("context"))} · ${ago(s.optLong("last"))}",
            trailing = dollars(s.optDouble("usd", 0.0)),
        ) { Link.attach(s.str("name")); Nav.go(Tab.Live) }
    }
}

private fun clock(epochS: Long): String =
    java.text.SimpleDateFormat("HH:mm", java.util.Locale.ROOT).format(java.util.Date(epochS * 1000))

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun CheckpointsPanel() {
    val agents = Link.tmux.map { it.str("name") }.filter { it.isNotEmpty() }
    var pick by remember { mutableStateOf(Link.openTitle.ifEmpty { agents.firstOrNull() ?: "" }) }
    LaunchedEffect(pick, Link.up) { if (pick.isNotEmpty() && Link.up) Link.ask("ListCheckpoints", "Checkpoints", JSONObject().put("tmux", pick)) }
    val r = Link.last["Checkpoints"]?.takeIf { it.str("tmux") == pick }
    Panel(title = "rewind", sub = pick.ifEmpty { "no agent" }) {
        T("a checkpoint is taken each time claude starts working. rewinding code checkpoints the current state first", H.FAINT, 11.sp, maxLines = 3)
        androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (a in agents.take(12)) Key(a, primary = a == pick, needsVm = false) { pick = a }
        }
        val list = r?.optJSONArray("list").objs().sortedByDescending { it.optLong("ts") }
        if (r == null) T(if (pick.isEmpty()) "pick an agent" else "loading…", H.FAINT, 11.sp)
        else if (list.isEmpty()) T("no checkpoints yet", H.FAINT, 11.sp)
        for (c in list.take(15)) Panel(title = c.str("prompt").lines().firstOrNull()?.take(60)?.ifEmpty { "checkpoint #${c.optLong("id")}" } ?: "", sub = "${ago(c.optLong("ts"))} · ${c.optInt("files")} files") {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Key("code", icon = "rotate-cw") { restore(c, code = true, chat = false) }
                Key("chat", icon = "message-square", enabled = c.optBoolean("chat"), why = "no conversation saved at this point") { restore(c, code = false, chat = true) }
                Key("both", icon = "refresh-cw", danger = true, enabled = c.optBoolean("chat"), why = "no conversation saved at this point") { restore(c, code = true, chat = true) }
            }
        }
    }
    val done = Link.last["CheckpointDone"]
    LaunchedEffect(done) { done?.let { Link.say(it.str("msg").ifEmpty { "rewound" }, bad = !it.optBoolean("ok")); Link.last.remove("CheckpointDone") } }
}

private fun restore(c: JSONObject, code: Boolean, chat: Boolean) =
    Link.msg("RestoreCheckpoint", JSONObject().put("id", c.optLong("id")).put("code", code).put("chat", chat))

/** Settings: paired devices; make one view-only or revoke it (v29). */
@Composable
fun DevicesPanel() {
    LaunchedEffect(Link.up) { if (Link.up && Link.serverVersion >= 29) Link.askUnit("ListDevices", "Devices") }
    val ds = Link.last["Devices"]?.optJSONArray("items").objs()
    Panel(title = "devices", sub = if (Link.serverVersion in 1..28) "needs v29" else "${ds.size} paired") {
        for (d in ds) {
            val view = d.str("role") == "ViewOnly"
            Row1(
                d.str("name") + if (d.optBoolean("me")) " (this phone)" else "",
                sub = (if (d.optBoolean("online")) "online" + d.str("path").let { p -> if (p.isNotEmpty()) " · $p" else "" } else "seen ${ago(d.optLong("last_seen"))}") + " · paired ${ago(d.optLong("paired"))}",
                pip = if (d.optBoolean("online")) H.GREEN else H.MUTED,
                trailing = if (view) "view only" else "",
            )
            if (!d.optBoolean("me")) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Key(if (view) "allow control" else "view only", icon = "eye") {
                    Link.msg("SetRole", JSONObject().put("id", d.str("id")).put("role", if (view) "Full" else "ViewOnly")); Link.askUnit("ListDevices", "Devices")
                }
                Key("revoke", icon = "x", danger = true) { Link.msg("RevokeDevice", JSONObject().put("id", d.str("id"))); Link.askUnit("ListDevices", "Devices") }
            }
        }
    }
}
