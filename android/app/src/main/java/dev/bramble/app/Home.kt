package dev.bramble.app

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.platform.LocalContext
import org.json.JSONObject
import kotlin.concurrent.thread
import kotlin.math.cos
import kotlin.math.sin

/** Home, folded from the Mac's (docs/design/mac/home.png) to one column on a phone. */
@Composable
fun HomeScreen(compact: Boolean) {
    // busiest processes + network rates only while home is on screen
    DisposableEffect(Link.up) {
        if (Link.up) { Link.msg("Watch", JSONObject().put("procs", true).put("units", false)); Link.msg("WatchNet", JSONObject().put("on", true)) }
        onDispose { if (Link.up) { Link.msg("Watch", JSONObject().put("procs", false).put("units", false)); Link.msg("WatchNet", JSONObject().put("on", false)) } }
    }
    Page {
        if (!Link.up && Link.machine == null) { Offline(); return@Page }
        Dial(compact)
        Stats()
        TaskBox()
        if (compact) { RunPanel(); TasksPanel(); Busiest(); Ports() }
        else Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) { RunPanel(); TasksPanel() }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) { Busiest(); Ports() }
        }
    }
}

@Composable
private fun Dial(compact: Boolean) {
    val m = Link.machine
    val cpu = ((m?.optDouble("cpu") ?: 0.0) * 100).toFloat().coerceIn(0f, 100f)
    val memU = m?.optLong("mem_used") ?: 0; val memT = m?.optLong("mem_total") ?: 1
    val mem = (memU * 100f / memT.coerceAtLeast(1)).coerceIn(0f, 100f)
    val busy = Link.tmux.count { it.str("status") == "Working" }
    val need = Link.tmux.count { it.str("status") == "NeedsYou" }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val g: Dp = if (compact) (maxWidth / 3.4f).coerceAtMost(130.dp) else 150.dp
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly, verticalAlignment = Alignment.CenterVertically) {
            Gauge(cpu, "cpu", "${m?.optInt("cores") ?: 0} cores", g, H.STEEL) { Nav.procSort = "cpu"; Nav.go(Tab.Procs) }
            Wolf(g * 1.15f) { Nav.go(Tab.Live) }
            Gauge(mem, "memory", "${human(memU)} of ${human(memT)}", g, H.COPPER) { Nav.procSort = "mem"; Nav.go(Tab.Procs) }
        }
    }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        T(m?.str("host")?.ifEmpty { null } ?: Link.server.substringBefore(':'), H.FG, 18.sp)
        T(
            when {
                need > 0 -> "$need need${if (need == 1) "s" else ""} you"
                busy > 0 -> "$busy on the hunt"
                else -> "the pack is resting"
            },
            if (need > 0) H.RED else if (busy > 0) H.AMBER else H.MUTED, 12.sp,
        )
    }
}

/** 270° ring like the Mac's, value in the middle. */
@Composable
private fun Gauge(pct: Float, label: String, sub: String, size: Dp, color: androidx.compose.ui.graphics.Color, open: () -> Unit) {
  // the detail line sits under the ring: inside it, "3.8 G of 23.4 G" ran into the arc on narrow phones
  Column(Modifier.clickable(onClickLabel = "processes by $label", onClick = open), horizontalAlignment = Alignment.CenterHorizontally) {
    Box(Modifier.size(size), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val sw = size.toPx() * .035f
            val inset = sw * 2
            val sz = Size(this.size.width - inset * 2, this.size.height - inset * 2)
            val tl = Offset(inset, inset)
            drawArc(H.LINE, 135f, 270f, false, tl, sz, style = Stroke(sw, cap = StrokeCap.Round))
            drawArc(color, 135f, 270f * pct / 100f, false, tl, sz, style = Stroke(sw, cap = StrokeCap.Round))
            // ticks
            val r = this.size.width / 2
            for (i in 0..27) {
                val a = Math.toRadians(135.0 + i * 10.0)
                val o = r - sw * .5f; val n = r - sw * 1.3f
                drawLine(H.BRONZE, Offset(r + (n * cos(a)).toFloat(), r + (n * sin(a)).toFloat()), Offset(r + (o * cos(a)).toFloat(), r + (o * sin(a)).toFloat()), 1f)
            }
            val a = Math.toRadians(135.0 + 270.0 * pct / 100.0)
            val rr = sz.width / 2
            drawCircle(H.FG, sw * .9f, Offset(r + (rr * cos(a)).toFloat(), r + (rr * sin(a)).toFloat()))
        }
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            T("${pct.toInt()}%", H.FG, (size.value / 5.5f).sp, FontWeight.Light)
            T(label.uppercase(), if (label == "memory") H.COPPER else H.STEEL, 9.5.sp, FontWeight.SemiBold)
        }
    }
    T(sub, H.FAINT, 10.sp, modifier = Modifier.widthIn(max = size + 24.dp), maxLines = 1)
  }
}

@Composable
private fun Wolf(size: Dp, open: () -> Unit) {
    Box(Modifier.size(size).clickable(onClickLabel = "live sessions", onClick = open), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val r = this.size.width / 2
            for (i in 0 until 60) {
                val a = Math.toRadians(i * 6.0)
                val long = i % 5 == 0
                val o = r; val n = r - (if (long) 7f else 4f)
                drawLine(H.BRONZE, Offset(r + (n * cos(a)).toFloat(), r + (n * sin(a)).toFloat()), Offset(r + (o * cos(a)).toFloat(), r + (o * sin(a)).toFloat()), 1.2f)
            }
            drawCircle(H.LINE, r * .80f, style = Stroke(1.5f))
            // dashed ring between the ticks and the inner ring
            for (i in 0 until 36) {
                val a0 = i * 10f
                drawArc(H.LINE, a0, 5f, false, Offset(r * .1f, r * .1f), Size(r * 1.8f, r * 1.8f), style = Stroke(1.5f))
            }
            // load as a thin arc on the inner ring
            val load = ((Link.health?.optDouble("load1") ?: Link.machine?.optDouble("load1") ?: 0.0) / (Link.machine?.optInt("cores")?.coerceAtLeast(1) ?: 1)).toFloat().coerceIn(0f, 1f)
            drawArc(H.STEEL, 90f, 360f * load, false, Offset(r * .2f, r * .2f), Size(r * 1.6f, r * 1.6f), style = Stroke(2f))
        }
        Box(Modifier.size(size * .56f).clip(CircleShape).background(H.MOON), contentAlignment = Alignment.BottomCenter) {
            Image(painterResource(R.drawable.ic_wolf_howl), null, Modifier.size(size * .50f).offset(x = size * .03f, y = size * .06f), colorFilter = ColorFilter.tint(H.BG))
        }
    }
}

@Composable
private fun Stats() {
    val m = Link.machine
    val net = Link.net
    val ports = Link.ports.size
    val items = listOf(
        Triple("down", rate(net?.optLong("rx_bps") ?: 0), "network in"),
        Triple("up", rate(net?.optLong("tx_bps") ?: 0), "network out"),
        Triple("load", "%.2f".format(Link.health?.optDouble("load1") ?: m?.optDouble("load1") ?: 0.0), "of ${m?.optInt("cores") ?: 0} cores"),
        Triple("disk", "${pct(m?.optLong("disk_used") ?: 0, m?.optLong("disk_total") ?: 0)}%", "${human(m?.optLong("disk_used") ?: 0)} of ${human(m?.optLong("disk_total") ?: 0)}"),
        Triple("uptime", uptime(m?.optLong("uptime_s") ?: 0), "$ports port${if (ports == 1) "" else "s"} open"),
    )
    Divider()
    BoxWithConstraints(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
        // five across when there's room (Mac), else rows of three
        val cols = if (maxWidth >= 560.dp) 5 else 3
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for (row in items.chunked(cols)) Row(Modifier.fillMaxWidth()) {
                for ((l, v, s) in row) Column(Modifier.weight(1f).padding(end = 8.dp)) {
                    Label(l); T(v, H.FG, 15.sp); T(s, H.FAINT, 10.sp)
                }
                repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
    Divider()
}

private fun rate(b: Long) = if (b < 1024) "$b B/s" else human(b) + "/s"
private fun pct(a: Long, b: Long) = if (b <= 0) 0 else (a * 100 / b).toInt()

/** "describe a task, enter starts it": an agent run in the current workspace. */
@Composable
private fun TaskBox() {
    var text by remember { mutableStateOf("") }
    var agent by remember { mutableStateOf("Claude") }
    var sent by remember { mutableStateOf("") }
    Column(
        Modifier.fillMaxWidth().background(H.PANEL, RoundedCornerShape(10.dp)).border(1.dp, H.LINE, RoundedCornerShape(10.dp)).padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Ico("send", 16.dp, H.FAINT); Spacer(Modifier.width(8.dp))
            Field(text, { text = it }, "describe a task, enter starts it", Modifier.weight(1f), singleLine = false, minHeight = 40.dp)
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Key(agent, icon = if (agent == "Claude") "bot" else "sparkles") { agent = if (agent == "Claude") "Agy" else "Claude" }
            T("in ${Nav.repoName()}", H.FAINT, 11.sp, modifier = Modifier.weight(1f))
            Key("team…", icon = "users") { WS.launch = text.trim(); text = "" }
            Key("start", primary = true, enabled = text.isNotBlank() && Link.up, why = "type a task first") {
                Link.startRun(agent, Nav.repo, text.trim(), null); sent = text.trim(); text = ""
            }
        }
        // jump into the run once the server says it started
        val started = Link.last["RunStarted"]
        LaunchedEffect(started) {
            if (sent.isNotEmpty() && started != null) { sent = ""; Link.openRun(started.optInt("run")) }
        }
        if (sent.isNotEmpty()) T("starting…", H.AMBER, 11.sp)
    }
}

/** RUN ON THE VM: quick chips + a command line, output streamed below. */
@Composable
private fun RunPanel() {
    var cmd by remember { mutableStateOf("") }
    var id by remember { mutableStateOf<Int?>(null) }
    Panel(title = "run on the vm", sub = "in ${Nav.repoName()}") {
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for ((l, c) in listOf("status" to "git status -sb", "log" to "git log --oneline -15", "disk" to "df -h /", "memory" to "free -h", "load" to "uptime"))
                Key(l) { cmd = c; id = Link.exec(Nav.repo, c) }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            T("$ ", H.ACCENT, 13.sp)
            Field(cmd, { cmd = it }, "run a command on the vm", Modifier.weight(1f))
            Spacer(Modifier.width(6.dp))
            Key("run", primary = true, enabled = cmd.isNotBlank() && Link.up, why = "type a command first") { id = Link.exec(Nav.repo, cmd) }
        }
        val out = id?.let { Link.streams[it] }
        val done = id?.let { Link.streamDone[it] }
        Box(Modifier.fillMaxWidth().heightIn(min = 90.dp, max = 320.dp).background(H.BG).border(1.dp, H.LINE).padding(8.dp)) {
            when {
                id == null -> T("output appears here", H.FAINT, 11.sp)
                out.isNullOrEmpty() && done == null -> T("running…", H.AMBER, 11.sp)
                else -> Column(Modifier.verticalScroll(rememberScrollState())) {
                    T(out ?: "", H.FG, 11.sp, maxLines = Int.MAX_VALUE)
                    if (done != null) T(done, if (done == "exit 0") H.GREEN else H.RED, 10.sp)
                }
            }
        }
    }
}

@Composable
private fun Busiest() {
    Panel(title = "busiest processes") {
        val p = Link.procs.sortedByDescending { it.optDouble("cpu") }.take(6)
        if (p.isEmpty()) T(if (Link.up) "loading…" else "offline", H.FAINT, 11.sp)
        for (x in p) Row(verticalAlignment = Alignment.CenterVertically) {
            T("%5.1f%%".format(x.optDouble("cpu") * 100), if (x.optDouble("cpu") > .5) H.AMBER else H.STEEL, 11.sp, modifier = Modifier.width(56.dp))
            T(procName(x.str("command")).take(60), H.FG, 11.5.sp, modifier = Modifier.weight(1f))
            T(human(x.optLong("mem")), H.FAINT, 10.5.sp)
        }
    }
}

@Composable
fun Ports() {
    val ctx = LocalContext.current
    Panel(title = "ports", sub = "preview here / open in your browser") {
        if (Link.ports.isEmpty()) T("no listening ports", H.FAINT, 11.sp)
        for (p in Link.ports.sortedBy { it.optInt("port") }) {
            val port = p.optInt("port")
            Row(verticalAlignment = Alignment.CenterVertically) {
                T(":$port", H.FG, 13.sp, modifier = Modifier.width(64.dp))
                Column(Modifier.weight(1f)) {
                    T(p.str("process"), H.FG, 11.5.sp)
                    T(p.str("cwd").replace(Regex("^/home/[^/]+"), "~"), H.FAINT, 10.sp)
                }
                Box(Modifier.size(40.dp).clickable { openPort(port, p.str("process"), inApp = true, ctx) }, contentAlignment = Alignment.Center) { Ico("eye", 16.dp) }
                Box(Modifier.size(40.dp).clickable { openPort(port, p.str("process"), inApp = false, ctx) }, contentAlignment = Alignment.Center) { Ico("external-link", 15.dp) }
            }
        }
    }
}

/** Tunnel a VM port and show it in the in-app browser or the phone's own. */
fun openPort(port: Int, title: String, inApp: Boolean, ctx: android.content.Context) {
    Link.say("opening :$port…")
    thread {
        val p = Link.forward(port)
        android.os.Handler(android.os.Looper.getMainLooper()).post {
            if (p <= 0) { Link.lastError = "couldn't tunnel :$port"; return@post }
            val url = "http://127.0.0.1:$p/"
            if (inApp) Nav.web = ":$port $title" to url
            else ctx.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url)))
        }
    }
}
