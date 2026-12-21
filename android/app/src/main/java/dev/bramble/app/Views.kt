package dev.bramble.app

import android.app.Activity
import android.net.Uri
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import org.json.JSONObject

// ------------------------------------------------------------------ pair

/** First run: same look as the Mac, one job: get a pair link in. */
@Composable
fun PairScreen(act: Activity) {
    var text by remember { mutableStateOf("") }
    // zxing-android-embedded asks for the camera itself and hands back the QR text
    val scan = androidx.activity.compose.rememberLauncherForActivityResult(com.journeyapps.barcodescanner.ScanContract()) { r ->
        val s = r.contents?.trim().orEmpty()
        val u = runCatching { Uri.parse(s) }.getOrNull()
        val srv = u?.takeIf { it.scheme == "bramble" }?.getQueryParameter("server")
        val tok = u?.getQueryParameter("token")
        when {
            s.isEmpty() -> Link.say(if (r.originalIntent?.hasExtra(com.google.zxing.client.android.Intents.Scan.MISSING_CAMERA_PERMISSION) == true) "camera permission denied, paste the link instead" else "scan cancelled")
            srv.isNullOrBlank() || tok.isNullOrBlank() -> { text = s; Link.say("that QR isn't a bramble pair link", bad = true) }
            else -> { text = s; Link.connect(act, srv, tok) }
        }
    }
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(48.dp))
        Ico("wolf-howl", 72.dp, H.ACCENT)
        Spacer(Modifier.height(12.dp))
        T("bramble", H.FG, 22.sp, FontWeight.SemiBold)
        T("your vm, in your pocket", H.FAINT, 12.sp)
        Spacer(Modifier.height(32.dp))
        Column(Modifier.widthIn(max = 460.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Step("1", "On the Mac: ⌘K → Pair phone. A QR shows up.")
            Step("2", "Scan it with the camera. The link opens this app and pairs.")
            Step("3", "No camera? On the vm run  bramble pairlink  and paste the link here.")
            Key("scan the QR", primary = true, icon = "qr-code", needsVm = false) {
                scan.launch(com.journeyapps.barcodescanner.ScanOptions().setDesiredBarcodeFormats(com.journeyapps.barcodescanner.ScanOptions.QR_CODE)
                    .setPrompt("point at the QR on the Mac").setBeepEnabled(false).setOrientationLocked(false))
            }
            T("or paste the link:", H.FAINT, 11.sp)
            Field(text, { text = it }, "bramble://pair?server=…&token=…", singleLine = false, minHeight = 64.dp)
            val u = runCatching { Uri.parse(text.trim()) }.getOrNull()
            val ok = u?.scheme == "bramble" && !u.getQueryParameter("server").isNullOrBlank() && !u.getQueryParameter("token").isNullOrBlank()
            Key(if (Link.connecting) "pairing…" else "pair", primary = true, icon = "link", enabled = ok && !Link.connecting, why = "paste the bramble:// link from the Mac first", needsVm = false) {
                Link.connect(act, u!!.getQueryParameter("server")!!, u.getQueryParameter("token")!!)
            }
            val err = when {
                Link.notPaired -> "the vm doesn't know this phone yet. make a fresh link"
                Link.connErr.isNotEmpty() -> Link.connErr
                else -> ""
            }
            if (err.isNotEmpty()) T(err, H.RED, 11.5.sp, maxLines = 4)
            if (text.isNotBlank() && !ok) T("that's not a bramble://pair link", H.AMBER, 11.sp)
            T("app ${BuildConfig.VERSION_NAME}", H.FAINT, 10.5.sp)
        }
    }
}

@Composable
private fun Step(n: String, text: String) {
    Row(verticalAlignment = Alignment.Top) {
        Box(Modifier.size(22.dp).border(1.dp, H.ACCENT), contentAlignment = Alignment.Center) { T(n, H.ACCENT, 11.sp) }
        Spacer(Modifier.width(12.dp))
        T(text, H.MUTED, 12.5.sp, maxLines = 4)
    }
}

// ------------------------------------------------------------------ terminal

@Composable
fun TermScreen() {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    BackHandler { Link.closeTerm() }
    var view by remember { mutableStateOf<TermView?>(null) }
    var mods by remember { mutableIntStateOf(0) }
    val tick = Link.termTick
    LaunchedEffect(tick) { view?.invalidate() }
    LaunchedEffect(Link.openSession) { view?.resync() }
    Column(Modifier.fillMaxSize().imePadding()) {
        Row(Modifier.fillMaxWidth().height(44.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(44.dp).clickable { Link.closeTerm() }, contentAlignment = Alignment.Center) { Ico("chevron-left", 18.dp) }
            Pip(if (Link.up) H.GREEN else H.AMBER)
            Spacer(Modifier.width(8.dp))
            T(listOf(Link.term.title, Link.openTitle).firstOrNull { it.isNotBlank() && it != "null" } ?: "session", H.FG, 13.sp, modifier = Modifier.weight(1f), maxLines = 1)
            if (Link.histUp > 0) T("↑${Link.histUp}  live ↓", H.ACCENT, 11.sp, modifier = Modifier.clickable { view?.toLive() }.padding(horizontal = 8.dp))
            else if (Link.term.offset > 0) T("↑${Link.term.offset}  live ↓", H.ACCENT, 11.sp, modifier = Modifier.clickable { Link.scroll(0) }.padding(horizontal = 8.dp))
            Box(Modifier.size(44.dp).clickable { view?.showKeyboard() }, contentAlignment = Alignment.Center) { Ico("keyboard", 16.dp) }
        }
        Divider()
        Box(Modifier.weight(1f).fillMaxWidth().background(H.BG).clipToBounds()) {
            AndroidView(
                factory = { c -> TermView(c).also { v -> view = v; v.onMods = { mods++ }; v.post { v.resync(); v.showKeyboard() } } },
                modifier = Modifier.fillMaxSize(),
            )
            when {
                Link.term.exited -> Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(H.PANEL).padding(12.dp)) {
                    T("session ended. back to go home", H.AMBER, 12.sp)
                }
                !Link.up -> Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(H.PANEL).padding(12.dp)) {
                    T("offline, reconnecting…", H.AMBER, 12.sp)
                }
                Link.term.rows == 0 -> Box(Modifier.align(Alignment.Center)) { T("attaching…", H.FAINT, 12.sp) }
            }
        }
        KeyBar(view, mods)
    }
}

/** esc tab ctrl alt arrows | ~ / - and friends, like the spec's key row. */
@Composable
private fun KeyBar(v: TermView?, mods: Int) {
    @Suppress("UNUSED_EXPRESSION") mods
    val keys = listOf(
        "esc" to "\u001b", "tab" to "\t", "ctrl" to "", "alt" to "",
        "←" to "\u001b[D", "↓" to "\u001b[B", "↑" to "\u001b[A", "→" to "\u001b[C",
        "|" to "|", "~" to "~", "/" to "/", "-" to "-",
        "home" to "\u001b[H", "end" to "\u001b[F", "pgup" to "\u001b[5~", "pgdn" to "\u001b[6~",
    )
    Row(
        Modifier.fillMaxWidth().background(H.PANEL).horizontalScroll(rememberScrollState()).padding(horizontal = 4.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for ((label, seq) in keys) {
            val on = (label == "ctrl" && v?.ctrl == true) || (label == "alt" && v?.alt == true)
            Box(
                Modifier.heightIn(min = 38.dp).widthIn(min = 42.dp)
                    .background(if (on) H.ACCENT.copy(alpha = .2f) else H.PANEL_HI)
                    .border(1.dp, if (on) H.ACCENT else H.LINE)
                    .clickable {
                        val t = v ?: return@clickable
                        when (label) {
                            "ctrl" -> { t.ctrl = !t.ctrl; t.onMods() }
                            "alt" -> { t.alt = !t.alt; t.onMods() }
                            else -> if (seq.length == 1) t.type(seq) else t.send(seq)
                        }
                    }
                    .padding(horizontal = 8.dp),
                contentAlignment = Alignment.Center,
            ) { T(label, if (on) H.FG else H.STEEL, 12.sp) }
        }
    }
}

// ------------------------------------------------------------------ web

/** In-app browser for tunneled ports and artifacts. chrome://inspect works from a laptop. */
@Composable
fun WebScreen(title: String, url: String, close: () -> Unit) {
    BackHandler { close() }
    var web by remember { mutableStateOf<WebView?>(null) }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(44.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(44.dp).clickable(onClick = close), contentAlignment = Alignment.Center) { Ico("x", 16.dp) }
            Column(Modifier.weight(1f)) {
                T(title, H.FG, 13.sp)
                T(url, H.FAINT, 10.sp)
            }
            Box(Modifier.size(44.dp).clickable { web?.reload() }, contentAlignment = Alignment.Center) { Ico("refresh-cw", 15.dp) }
            Box(Modifier.size(44.dp).clickable {
                runCatching { ctx.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, Uri.parse(url))) }
            }, contentAlignment = Alignment.Center) { Ico("external-link", 15.dp) }
        }
        Divider()
        AndroidView(factory = { c ->
            WebView.setWebContentsDebuggingEnabled(true)
            WebView(c).apply {
                settings.javaScriptEnabled = true
                settings.domStorageEnabled = true
                settings.builtInZoomControls = true
                settings.displayZoomControls = false
                settings.useWideViewPort = true
                settings.loadWithOverviewMode = true
                setBackgroundColor(0xFF070707.toInt())
                webViewClient = WebViewClient()
                loadUrl(url)
                web = this
            }
        }, modifier = Modifier.fillMaxSize())
    }
}

// ------------------------------------------------------------------ agent run

/** One agent run: transcript blocks, questions, and a prompt box. */
@Composable
fun RunScreen() {
    val id = Link.openRun ?: return
    BackHandler { Link.closeRun() }
    val info = Link.runs.firstOrNull { it.optInt("id") == id }
    var prompt by remember(id) { mutableStateOf("") }
    val st = rememberLazyListState()
    LaunchedEffect(Link.blocks.size) { if (Link.blocks.isNotEmpty()) st.animateScrollToItem(Link.blocks.size - 1) }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(Unit) { Link.autoAllow = ctx.getSharedPreferences("bramble", 0).getBoolean("auto", false) }
    // auto mode: plain permission questions (first option Allow) are answered for you; real questions are not
    LaunchedEffect(Link.blocks.size, Link.autoAllow) {
        if (!Link.autoAllow) return@LaunchedEffect
        Link.blocks.forEachIndexed { i, b ->
            val a = b.optJSONObject("Ask") ?: return@forEachIndexed
            val opts = a.optJSONArray("options")
            if (a.isNull("answered") && opts != null && opts.length() > 0 && opts.optString(0).equals("allow", ignoreCase = true)) {
                Link.msg("Answer", JSONObject().put("run", id).put("block", i).put("option", 0))
            }
        }
    }
    Column(Modifier.fillMaxSize().imePadding()) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clickable { Link.closeRun() }, contentAlignment = Alignment.Center) { Ico("chevron-left", 18.dp) }
            Ico(if (info?.str("kind") == "Agy") "sparkles" else "bot", 16.dp)
            Spacer(Modifier.width(8.dp))
            Column(Modifier.weight(1f)) {
                T(info?.str("title")?.ifEmpty { null } ?: "run $id", H.FG, 13.sp)
                T(listOfNotNull(
                    info?.let { H.statusWord(it.str("status")) }?.ifEmpty { null },
                    info?.str("activity")?.ifEmpty { null },
                    info?.optDouble("cost_usd")?.takeIf { it > 0 }?.let { "$%.2f".format(it) },
                ).joinToString("  ·  "), H.FAINT, 10.5.sp)
            }
            Key(if (Link.autoAllow) "auto on" else "auto", primary = Link.autoAllow, needsVm = false) {
                Link.autoAllow = !Link.autoAllow
                ctx.getSharedPreferences("bramble", 0).edit().putBoolean("auto", Link.autoAllow).apply()
                // v41: tell the VM, so every run is auto-allowed even when no app has it open
                if (Link.serverVersion >= 41) Link.msg("SetAuto", JSONObject().put("run", JSONObject.NULL).put("on", Link.autoAllow))
                Link.say(if (Link.autoAllow) "auto mode: permission questions are allowed for you on every run, app open or not" else "auto mode off")
            }
            Spacer(Modifier.width(6.dp))
            if (info?.optBoolean("alive") == true) {
                if (info.str("status") == "Working") Key("stop", icon = "square") { Link.msg("Interrupt", JSONObject().put("run", id)) }
                Spacer(Modifier.width(6.dp))
                Key("", icon = "power", danger = true) { Link.msg("StopRun", JSONObject().put("run", id)) }
                Spacer(Modifier.width(8.dp))
            }
        }
        Divider()
        LazyColumn(Modifier.weight(1f).fillMaxWidth(), state = st, contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (Link.blocks.isEmpty()) item { Note(if (Link.up) "loading transcript…" else "offline") }
            items(Link.blocks.size) { i -> BlockView(id, i, Link.blocks[i]) }
        }
        Divider()
        Row(Modifier.fillMaxWidth().background(H.PANEL).padding(8.dp), verticalAlignment = Alignment.Bottom) {
            Field(prompt, { prompt = it }, if (info?.optBoolean("alive") == false) "run ended" else "tell it something…", Modifier.weight(1f), singleLine = false)
            Spacer(Modifier.width(6.dp))
            Key("", icon = "send", primary = true, enabled = prompt.isNotBlank() && Link.up && info?.optBoolean("alive") != false, why = "type a message (or the run has ended)") {
                Link.msg("Prompt", JSONObject().put("run", id).put("text", prompt.trim())); prompt = ""
            }
        }
    }
}

// "[from the product manager] ..." is mail the company put in this run's inbox, not something Minhaj typed
private val MAIL = Regex("^\\[([^\\]]{1,70})\\]\\s*(.*)", RegexOption.DOT_MATCHES_ALL)

/** Claude Code's transcript: no boxes, a dot per step, results indented under it, everything visible, tap to see all of one. */
@Composable
private fun BlockView(run: Int, index: Int, b: JSONObject) {
    val kind = b.keys().asSequence().firstOrNull() ?: return
    val v = b.optJSONObject(kind) ?: JSONObject()
    val ind = Modifier.padding(start = 14.dp)
    when (kind) {
        "User" -> {
            var open by remember { mutableStateOf(false) }
            val raw = v.str("text")
            val m = MAIL.find(raw)
            Column(Modifier.fillMaxWidth().clickable { open = !open }) {
                if (m != null) {
                    T("mail · " + m.groupValues[1], H.FAINT, 10.5.sp)
                    T(m.groupValues[2], H.MUTED, 11.sp, maxLines = if (open) Int.MAX_VALUE else 4, modifier = ind)
                } else Row {
                    T("> ", H.GREEN, 12.sp, FontWeight.Bold)
                    T(raw, H.FG, 12.sp, maxLines = if (open) Int.MAX_VALUE else 12, modifier = Modifier.weight(1f))
                }
            }
        }
        "Text" -> Row {
            T("\u25CF ", H.FG, 12.sp)
            Box(Modifier.weight(1f)) { Md(v.str("text")) }
        }
        "Thinking" -> {
            var open by remember { mutableStateOf(false) }
            Column(Modifier.fillMaxWidth().clickable { open = !open }) {
                T("thinking", H.FAINT, 10.5.sp)
                T(v.str("text"), H.FAINT, 11.sp, maxLines = if (open) Int.MAX_VALUE else 5, modifier = ind)
            }
        }
        "Tool" -> ToolBlock(v)
        "Plan" -> Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            T("plan", H.FAINT, 10.5.sp)
            for (it in v.optJSONArray("items").objs()) {
                val s = it.str("state")
                val done = s == "Done" || s == "Completed" || s == "completed"
                val doing = s == "Active" || s == "InProgress" || s == "in_progress"
                Row(ind) {
                    T(if (done) "[x] " else if (doing) "[~] " else "[ ] ", if (doing) H.AMBER else H.FAINT, 11.5.sp)
                    T(it.str("text").ifEmpty { it.str("title") }, if (done) H.FAINT else H.FG, 11.5.sp, maxLines = 4, modifier = Modifier.weight(1f))
                }
            }
        }
        "Ask" -> Column(Modifier.fillMaxWidth().border(1.dp, H.AMBER).padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            T(v.str("title"), H.FG, 12.sp, FontWeight.SemiBold, maxLines = 6)
            if (v.str("detail").isNotEmpty()) T(v.str("detail"), H.MUTED, 11.sp, maxLines = 20)
            val answered = !v.isNull("answered")
            val opts = v.optJSONArray("options")
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (k in 0 until (opts?.length() ?: 0)) {
                    val picked = answered && v.optInt("answered", -1) == k
                    Key(opts!!.optString(k), primary = picked, enabled = !answered, why = "already answered") {
                        Link.msg("Answer", JSONObject().put("run", run).put("block", index).put("option", k))
                    }
                }
            }
        }
        "Notice" -> T(v.str("text"), if (v.optBoolean("error")) H.RED else H.AMBER, 11.sp, maxLines = 10)
        "TurnEnd" -> T("%.1fs  \u00B7  $%.3f".format(v.optLong("duration_ms") / 1000.0, v.optDouble("cost_usd")), H.FAINT, 10.sp)
        else -> T(kind, H.FAINT, 10.sp)
    }
}

@Composable
private fun ToolBlock(v: JSONObject) {
    var open by remember { mutableStateOf(false) }
    val c = when (v.str("state")) { "Done", "Completed" -> H.GREEN; "Failed", "Error" -> H.RED; "Running", "Pending" -> H.AMBER; else -> H.FAINT }
    val title = v.str("title").ifEmpty { v.str("kind").ifEmpty { "tool" } }
    val detail = v.str("detail")
    val out = v.str("output").trim()
    val d = v.optJSONObject("diff")
    val ind = Modifier.padding(start = 14.dp)
    Column(Modifier.fillMaxWidth().clickable { open = !open }, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row {
            T("\u25CF ", c, 12.sp)
            T(title, H.FG, 12.sp, FontWeight.SemiBold, maxLines = if (open) 6 else 2, modifier = Modifier.weight(1f))
        }
        if (detail.isNotEmpty() && detail != title) T(detail, H.FAINT, 11.sp, maxLines = if (open) 30 else 1, modifier = ind)
        if (d != null) T("+${d.optInt("added")} \u2212${d.optInt("removed")}  ${d.str("path")}", H.MUTED, 11.sp, modifier = ind)
        if (out.isNotEmpty()) Row(ind) {
            T("\u2514 ", H.FAINT, 11.sp)
            T(if (open) out.take(8000) else out.lines().take(3).joinToString("\n"), H.FAINT, 11.sp, maxLines = if (open) 80 else 3, modifier = Modifier.weight(1f))
        }
        if (open && d != null) Box(Modifier.heightIn(max = 360.dp)) { DiffBody(d) }
    }
}
