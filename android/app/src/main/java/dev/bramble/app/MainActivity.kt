package dev.bramble.app

import android.annotation.SuppressLint
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.concurrent.thread

// One palette, matching the terminal. Accent = "fine", amber = "needs you".
private val Bg = Color(0xFF0E1012)
private val Surface = Color(0xFF16191C)
private val Line = Color(0xFF23282D)
private val Text = Color(0xFFE6E8EB)
private val Dim = Color(0xFF8B9299)
private val Accent = Color(0xFF7FD18B)
private val Amber = Color(0xFFE5B454)
private val Red = Color(0xFFE5736B)
private val Mono = FontFamily.Monospace

class MainActivity : ComponentActivity() {
    private var pairLink by mutableStateOf<Uri?>(null)

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        enableEdgeToEdge()
        pairLink = intent?.data
        Link.resume(this)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(background = Bg, surface = Surface, primary = Accent)) {
                Box(Modifier.fillMaxSize().background(Bg).safeDrawingPadding()) { App() }
            }
        }
    }

    override fun onNewIntent(i: Intent) {
        super.onNewIntent(i)
        i.data?.let { pairLink = it }
    }

    @Composable
    private fun App() {
        // A scanned bramble://pair link wins over everything else.
        LaunchedEffect(pairLink) {
            val u = pairLink ?: return@LaunchedEffect
            val s = u.getQueryParameter("server"); val t = u.getQueryParameter("token")
            if (!s.isNullOrBlank() && !t.isNullOrBlank()) Link.connect(this@MainActivity, s, t)
            pairLink = null
        }
        var web by remember { mutableStateOf<Pair<String, String>?>(null) } // title, url
        when {
            Link.server.isEmpty() || (Link.notPaired && !Link.up) -> PairScreen()
            web != null -> WebScreen(web!!.first, web!!.second) { web = null }
            Link.openSession != null -> TerminalScreen()
            else -> HomeScreen(onOpen = { t, u -> web = t to u })
        }
    }

    // ---------------------------------------------------------------- pair

    @Composable
    private fun PairScreen() {
        var text by remember { mutableStateOf("") }
        val clip = LocalClipboardManager.current
        Column(Modifier.fillMaxSize().padding(24.dp), verticalArrangement = Arrangement.Center) {
            Text("bramble", color = Text, fontSize = 28.sp, fontWeight = FontWeight.SemiBold, fontFamily = Mono)
            Spacer(Modifier.height(6.dp))
            Text("Pair this phone with the VM.", color = Dim, fontSize = 15.sp)
            Spacer(Modifier.height(28.dp))
            Step("1", "On the VM run", "brambled pair-qr")
            Step("2", "Scan the QR with the camera. It opens this app and pairs.", null)
            Step("3", "No camera? Copy the bramble://pair link it prints and paste it here.", null)
            Spacer(Modifier.height(12.dp))
            Field(text, { text = it }, "bramble://pair?server=…&token=…")
            Spacer(Modifier.height(10.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                val u = runCatching { Uri.parse(text.trim()) }.getOrNull()
                val ok = u?.scheme == "bramble" && u.getQueryParameter("server") != null && u.getQueryParameter("token") != null
                Button(
                    onClick = { Link.connect(this@MainActivity, u!!.getQueryParameter("server")!!, u.getQueryParameter("token")!!) },
                    enabled = ok && !Link.connecting,
                    colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Bg),
                ) { Text(if (Link.connecting) "Pairing…" else "Pair") }
                Spacer(Modifier.width(12.dp))
                TextButton(onClick = { clip.getText()?.let { text = it.text } }) { Text("Paste", color = Dim) }
            }
            val err = when {
                Link.notPaired -> "The VM didn't accept this phone. Pairing links last 10 minutes, so make a new one."
                Link.connErr.isNotEmpty() && Link.server.isNotEmpty() -> Link.connErr
                else -> ""
            }
            if (err.isNotEmpty()) {
                Spacer(Modifier.height(14.dp))
                Text(err, color = Red, fontSize = 13.sp)
            }
        }
    }

    @Composable
    private fun Step(n: String, s: String, code: String?) {
        Row(Modifier.padding(bottom = 14.dp)) {
            Text(n, color = Accent, fontFamily = Mono, fontSize = 14.sp, modifier = Modifier.width(22.dp))
            Column {
                Text(s, color = Text, fontSize = 14.sp)
                if (code != null) {
                    Spacer(Modifier.height(6.dp))
                    Text(code, color = Text, fontFamily = Mono, fontSize = 14.sp,
                        modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(Surface).padding(horizontal = 10.dp, vertical = 6.dp))
                }
            }
        }
    }

    @Composable
    private fun Field(v: String, on: (String) -> Unit, hint: String) {
        Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(Surface).border(1.dp, Line, RoundedCornerShape(8.dp)).padding(12.dp)) {
            if (v.isEmpty()) Text(hint, color = Dim, fontFamily = Mono, fontSize = 13.sp)
            BasicTextField(v, on, textStyle = TextStyle(color = Text, fontFamily = Mono, fontSize = 13.sp),
                cursorBrush = SolidColor(Accent), modifier = Modifier.fillMaxWidth())
        }
    }

    // ---------------------------------------------------------------- home

    @Composable
    private fun HomeScreen(onOpen: (String, String) -> Unit) {
        var tab by rememberSaveable { mutableIntStateOf(0) }
        Column(Modifier.fillMaxSize()) {
            Header()
            ConnBanner()
            Row(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
                TabLabel("Sessions", tab == 0) { tab = 0 }
                Spacer(Modifier.width(20.dp))
                TabLabel("Artifacts", tab == 1) { tab = 1; if (Link.artifactsState == "idle") Link.loadArtifacts() }
            }
            HorizontalDivider(color = Line)
            if (tab == 0) Sessions() else Artifacts(onOpen)
        }
    }

    @Composable
    private fun Header() {
        val m = Link.machine
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(8.dp).clip(RoundedCornerShape(4.dp)).background(if (Link.up) Accent else Dim))
            Spacer(Modifier.width(8.dp))
            Text(m?.host ?: "bramble", color = Text, fontFamily = Mono, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.weight(1f))
            if (m != null) {
                Text(
                    "cpu ${(m.cpu * 100).toInt()}%  mem ${gb(m.memUsed)}/${gb(m.memTotal)}  disk ${(100 * m.diskUsed / m.diskTotal.coerceAtLeast(1))}%",
                    color = Dim, fontFamily = Mono, fontSize = 11.sp,
                )
            }
            var menu by remember { mutableStateOf(false) }
            Box {
                TextButton(onClick = { menu = true }) { Text("⋯", color = Dim, fontSize = 18.sp) }
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem({ Text("Unpair this phone") }, onClick = { menu = false; Link.forget(this@MainActivity) })
                }
            }
        }
    }

    @Composable
    private fun ConnBanner() {
        val msg = when {
            Link.up -> return
            Link.connecting -> "Connecting to the VM…"
            Link.connErr.isNotEmpty() -> "Offline: ${Link.connErr}. Retrying."
            else -> "Connecting to the VM…"
        }
        Text(msg, color = if (Link.connErr.isNotEmpty()) Amber else Dim, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth().background(Surface).padding(horizontal = 16.dp, vertical = 8.dp))
    }

    @Composable
    private fun TabLabel(s: String, on: Boolean, click: () -> Unit) {
        Column(Modifier.clickable(onClick = click).padding(vertical = 8.dp)) {
            Text(s, color = if (on) Text else Dim, fontSize = 14.sp, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal)
            Spacer(Modifier.height(6.dp))
            Box(Modifier.height(2.dp).width(24.dp).background(if (on) Accent else Color.Transparent))
        }
    }

    private fun rank(s: String) = when (s) { "NeedsYou" -> 0; "Working" -> 1; "Idle" -> 2; else -> 3 }

    @Composable
    private fun Sessions() {
        val list = Link.tmux.sortedWith(compareBy({ rank(it.status) }, { it.name }))
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Chip("+ shell") { Link.newTmux("phone", emptyList()) }
                Chip("+ claude") { Link.newTmux("claude", listOf("claude")) }
                Chip("+ agy") { Link.newTmux("agy", listOf("agy")) }
            }
            if (Link.lastError.isNotEmpty()) {
                Text(Link.lastError, color = Red, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 16.dp).clickable { Link.lastError = "" })
            }
            when {
                !Link.tmuxLoaded -> Hint(if (Link.up) "Loading sessions…" else "Sessions show up once connected.")
                list.isEmpty() -> Hint("No tmux sessions on the VM. Start one above.")
                else -> LazyColumn(Modifier.fillMaxSize()) {
                    items(list, key = { it.name }) { t -> SessionRow(t) }
                }
            }
        }
    }

    @Composable
    private fun SessionRow(t: Tmux) {
        val (dot, label) = when (t.status) {
            "NeedsYou" -> Amber to "needs you"
            "Working" -> Accent to "working"
            "Idle" -> Dim to "idle"
            else -> Line to ""
        }
        Row(
            Modifier.fillMaxWidth().clickable(enabled = Link.up) { Link.attach(t.name) }.padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(8.dp).clip(RoundedCornerShape(4.dp)).background(dot))
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(t.name, color = Text, fontFamily = Mono, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, false))
                    if (label.isNotEmpty() && t.agent != null) {
                        Spacer(Modifier.width(8.dp))
                        Text(label, color = dot, fontSize = 12.sp)
                    }
                }
                Text("${t.command} · ${t.cwd.replace(Regex("^/home/[^/]+"), "~")}", color = Dim, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (t.attached > 0) Text("${t.attached} on", color = Dim, fontSize = 11.sp)
        }
        HorizontalDivider(color = Line, modifier = Modifier.padding(start = 36.dp))
    }

    @Composable
    private fun Artifacts(onOpen: (String, String) -> Unit) {
        var opening by remember { mutableStateOf("") }
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Last 30 days in ~/work", color = Dim, fontSize = 12.sp, modifier = Modifier.weight(1f))
                TextButton(onClick = { Link.loadArtifacts() }, enabled = Link.up && Link.artifactsState != "loading") { Text("Refresh", color = Dim) }
            }
            if (opening.isNotEmpty()) Text(opening, color = Amber, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 16.dp))
            when {
                !Link.up && Link.artifacts.isEmpty() -> Hint("Artifacts show up once connected.")
                Link.artifactsState == "loading" && Link.artifacts.isEmpty() -> Hint("Scanning ~/work…")
                Link.artifacts.isEmpty() -> Hint("Nothing new. Pages, images, PDFs and notebooks the agents make land here.")
                else -> LazyColumn(Modifier.fillMaxSize()) {
                    items(Link.artifacts, key = { it.rel }) { a ->
                        Row(
                            Modifier.fillMaxWidth().clickable {
                                opening = "Opening…"
                                thread {
                                    val u = Link.artifactUrl(a.rel)
                                    runOnUiThread {
                                        if (u == null) { opening = "Couldn't open a tunnel to the file server."; return@runOnUiThread }
                                        opening = ""
                                        if (a.kind == "pdf") startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(u)))
                                        else onOpen(a.rel.substringAfterLast('/'), u)
                                    }
                                }
                            }.padding(horizontal = 16.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(a.kind, color = Accent, fontFamily = Mono, fontSize = 11.sp, modifier = Modifier.width(64.dp))
                            Column(Modifier.weight(1f)) {
                                Text(a.rel.substringAfterLast('/'), color = Text, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text("${a.project} · ${ago(a.mtime)}", color = Dim, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun Chip(s: String, click: () -> Unit) {
        Text(s, color = if (Link.up) Text else Dim, fontFamily = Mono, fontSize = 13.sp,
            modifier = Modifier.clip(RoundedCornerShape(6.dp)).border(1.dp, Line, RoundedCornerShape(6.dp))
                .clickable(enabled = Link.up, onClick = click).padding(horizontal = 12.dp, vertical = 7.dp))
    }

    @Composable
    private fun Hint(s: String) {
        Text(s, color = Dim, fontSize = 14.sp, modifier = Modifier.padding(24.dp))
    }

    // ---------------------------------------------------------------- terminal

    @Composable
    private fun TerminalScreen() {
        BackHandler { Link.close() }
        var view by remember { mutableStateOf<TermView?>(null) }
        var mods by remember { mutableIntStateOf(0) } // bumps when ctrl/alt change
        val tick = Link.termTick
        LaunchedEffect(tick) { view?.invalidate() }
        LaunchedEffect(Link.openSession) { view?.resync() }
        Column(Modifier.fillMaxSize().imePadding()) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = { Link.close() }) { Text("‹", color = Dim, fontSize = 20.sp) }
                Text(Link.term.title.ifEmpty { Link.openTitle }, color = Text, fontFamily = Mono, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                if (!Link.up) Text("offline", color = Amber, fontSize = 12.sp, modifier = Modifier.padding(end = 12.dp))
                else if (Link.term.offset > 0) Text("↑${Link.term.offset}  live ↓", color = Accent, fontSize = 12.sp,
                    modifier = Modifier.clickable { Link.scroll(0) }.padding(end = 12.dp))
            }
            Box(Modifier.weight(1f).fillMaxWidth()) {
                AndroidView(factory = { c -> TermView(c).also { v -> view = v; v.onMods = { mods++ }; v.post { v.resync(); v.showKeyboard() } } },
                    modifier = Modifier.fillMaxSize())
                if (Link.term.exited) Text("Session ended. Back to go home.", color = Amber, fontSize = 13.sp,
                    modifier = Modifier.align(Alignment.BottomCenter).background(Surface).padding(10.dp))
                else if (Link.term.rows == 0) Text("Attaching…", color = Dim, fontSize = 13.sp, modifier = Modifier.align(Alignment.Center))
            }
            KeyBar(view, mods)
        }
    }

    @Composable
    private fun KeyBar(v: TermView?, @Suppress("UNUSED_PARAMETER") mods: Int) {
        val keys = listOf(
            "esc" to "\u001b", "tab" to "\t", "ctrl" to "", "alt" to "",
            "←" to "\u001b[D", "↓" to "\u001b[B", "↑" to "\u001b[A", "→" to "\u001b[C",
            "|" to "|", "~" to "~", "/" to "/", "-" to "-",
            "home" to "\u001b[H", "end" to "\u001b[F", "pgup" to "\u001b[5~", "pgdn" to "\u001b[6~",
        )
        Row(Modifier.fillMaxWidth().background(Surface).horizontalScroll(rememberScrollState()).padding(vertical = 4.dp, horizontal = 4.dp)) {
            for ((label, seq) in keys) {
                val on = (label == "ctrl" && v?.ctrl == true) || (label == "alt" && v?.alt == true)
                Text(label, color = if (on) Bg else Text, fontFamily = Mono, fontSize = 14.sp,
                    modifier = Modifier.padding(2.dp).clip(RoundedCornerShape(6.dp)).background(if (on) Accent else Bg)
                        .clickable {
                            val t = v ?: return@clickable
                            when (label) {
                                "ctrl" -> { t.ctrl = !t.ctrl; t.onMods() }
                                "alt" -> { t.alt = !t.alt; t.onMods() }
                                else -> if (seq.length == 1 && seq[0].code >= 0x20) t.type(seq) else t.send(seq)
                            }
                        }
                        .padding(horizontal = 12.dp, vertical = 9.dp))
            }
        }
    }

    // ---------------------------------------------------------------- web

    @SuppressLint("SetJavaScriptEnabled")
    @Composable
    private fun WebScreen(title: String, url: String, close: () -> Unit) {
        BackHandler { close() }
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = close) { Text("‹", color = Dim, fontSize = 20.sp) }
                Text(title, color = Text, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            }
            AndroidView(factory = { c ->
                WebView.setWebContentsDebuggingEnabled(true) // chrome://inspect from a laptop
                WebView(c).apply {
                    settings.javaScriptEnabled = true
                    settings.domStorageEnabled = true
                    settings.builtInZoomControls = true
                    settings.displayZoomControls = false
                    settings.useWideViewPort = true
                    settings.loadWithOverviewMode = true
                    setBackgroundColor(0xFF0E1012.toInt())
                    webViewClient = WebViewClient()
                    loadUrl(url)
                }
            }, modifier = Modifier.fillMaxSize())
        }
    }
}

private fun gb(b: Long) = "%.1fG".format(b / 1e9)

private fun ago(mtime: Long): String {
    val s = System.currentTimeMillis() / 1000 - mtime
    return when {
        s < 3600 -> "${(s / 60).coerceAtLeast(1)}m ago"
        s < 86400 -> "${s / 3600}h ago"
        else -> "${s / 86400}d ago"
    }
}
