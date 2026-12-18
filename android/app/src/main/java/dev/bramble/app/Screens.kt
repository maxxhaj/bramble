package dev.bramble.app

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import org.json.JSONObject

// ------------------------------------------------------------------ live

/** Every tmux session (agents first, needs-you on top) and the agent runs. */
@Composable
fun LiveScreen() {
    var name by remember { mutableStateOf("") }
    var cmd by remember { mutableStateOf("shell") }
    Column(Modifier.fillMaxSize()) {
        Head("Agents", "${Link.tmux.size} sessions · ${Link.runs.count { it.optBoolean("alive") }} runs")
        LazyColumn(Modifier.weight(1f)) {
            item {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Label("new session in ${Nav.repoName()}")
                    Field(name, { name = it }, "name (optional)")
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        for (c in listOf("shell", "claude", "agy")) Key(c, primary = cmd == c, icon = when (c) { "claude" -> "bot"; "agy" -> "sparkles"; else -> "terminal" }) { cmd = c }
                        Spacer(Modifier.weight(1f))
                        Key("open", primary = true, icon = "plus", enabled = Link.up) {
                            val n = name.trim().ifEmpty { Nav.repoName() + "-" + cmd + "-" + (System.currentTimeMillis() / 1000 % 10000) }
                            Link.newTmux(n, Nav.repo, if (cmd == "shell") emptyList() else listOf(cmd))
                            name = ""
                        }
                    }
                }
                Divider()
            }
            if (!Link.up && Link.tmux.isEmpty()) item { Offline() }
            else if (!Link.tmuxLoaded) item { Note("loading…") }
            else if (Link.tmux.isEmpty()) item { Note("no tmux sessions. open one above") }
            val order = mapOf("NeedsYou" to 0, "Working" to 1, "Idle" to 2)
            items(Link.tmux.sortedWith(compareBy({ order[it.str("status")] ?: 3 }, { it.str("name") })), key = { "t" + it.str("name") }) { s ->
                SessionRow(s)
            }
            val runs = Link.runs.sortedByDescending { it.optLong("started_at") }
            if (runs.isNotEmpty()) item { Label("agent runs", Modifier.padding(start = 14.dp, top = 14.dp, bottom = 4.dp)) }
            items(runs, key = { "r" + it.optInt("id") }) { r ->
                Row1(
                    r.str("title").ifEmpty { "run ${r.optInt("id")}" },
                    sub = listOf(H.statusWord(r.str("status")), r.str("activity"), r.str("cwd").substringAfterLast('/')).filter { it.isNotEmpty() }.joinToString("  ·  "),
                    icon = if (r.str("kind") == "Agy") "sparkles" else "bot",
                    pip = if (r.optBoolean("alive")) H.status(r.str("status")) else H.FAINT,
                    trailing = if (r.optDouble("cost_usd") > 0) "$%.2f".format(r.optDouble("cost_usd")) else ago(r.optLong("started_at")),
                ) { Link.openRun(r.optInt("id")) }
            }
        }
    }
}

// ------------------------------------------------------------------ files

@Composable
fun FilesScreen() {
    var path by remember(Nav.repo) { mutableStateOf(Nav.repo.ifEmpty { "~" }) }
    LaunchedEffect(path, Link.up) { if (Link.up) Link.ask("ListDir", "Dir", JSONObject().put("path", path)) }
    val dir = Link.last["Dir"]
    val ctx = LocalContext.current
    val pick = rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.OpenDocument()) { u ->
        if (u != null) Transfer.upload(ctx, u, path) { Link.ask("ListDir", "Dir", JSONObject().put("path", path)) }
    }
    Column(Modifier.fillMaxSize()) {
        Head(path.replace(Regex("^/home/[^/]+"), "~"), "files") {
            Key("up", icon = "arrow-up", enabled = path.count { it == '/' } > 1, why = "already at the top") { path = path.substringBeforeLast('/') }
            Key("", icon = "upload", enabled = Link.up && !Transfer.busy) { pick.launch(arrayOf("*/*")) }
            Key("", icon = "refresh-cw") { Link.ask("ListDir", "Dir", JSONObject().put("path", path)) }
        }
        TransferStrip()
        when {
            !Link.up && dir == null -> Offline()
            dir == null -> Note("loading…")
            else -> {
                val es = dir.optJSONArray("entries").objs().sortedWith(compareBy({ it.str("kind") != "Dir" }, { it.str("name").lowercase() }))
                if (es.isEmpty()) Note("empty folder")
                LazyColumn {
                    items(es, key = { it.str("name") }) { e ->
                        val full = dir.str("path").trimEnd('/') + "/" + e.str("name")
                        val isDir = e.str("kind") == "Dir"
                        Row1(
                            e.str("name"), sub = if (isDir) "" else human(e.optLong("size")),
                            icon = if (isDir) "folder" else fileIcon(e.str("name")),
                            iconColor = if (isDir) H.STEEL else H.MUTED,
                            trailing = ago(e.optLong("mtime")),
                        ) { if (isDir) path = full else Nav.file = full }
                    }
                }
            }
        }
    }
}

fun fileIcon(n: String) = when (n.substringAfterLast('.', "").lowercase()) {
    "png", "jpg", "jpeg", "gif", "webp", "svg" -> "image"
    "md", "txt", "rst" -> "file-text"
    "diff", "patch" -> "file-diff"
    "db", "sqlite", "sqlite3" -> "database"
    else -> "file"
}

/**
 * File viewer and editor: line numbers, edit + save (refused if someone else changed it),
 * live reload via WatchFiles, git blame gutter, clipboard both ways, download to the phone.
 */
@Composable
fun FileView(path: String, close: () -> Unit) {
    val ctx = LocalContext.current
    var editing by remember(path) { mutableStateOf(false) }
    var draft by remember(path) { mutableStateOf("") }
    var mtime by remember(path) { mutableStateOf(0L) }
    var changed by remember(path) { mutableStateOf(false) } // changed on disk while editing
    var blame by remember(path) { mutableStateOf(false) }
    var status by remember(path) { mutableStateOf("") }
    val load = { Link.ask("ReadFile", "File", JSONObject().put("path", path).put("max", 512 * 1024)) }
    androidx.activity.compose.BackHandler { if (editing) editing = false else close() }
    LaunchedEffect(path) { load() }
    DisposableEffect(path) {
        Link.msg("WatchFiles", JSONObject().put("paths", JSONArray().put(path)))
        onDispose { Link.msg("WatchFiles", JSONObject().put("paths", JSONArray())) }
    }
    val f = Link.last["File"]?.takeIf { it.str("path") == path }
    LaunchedEffect(f) { if (f != null) mtime = f.optLong("mtime") }
    val fc = Link.last["FileChanged"]
    LaunchedEffect(fc) {
        if (fc != null && fc.str("path") == path && fc.optLong("mtime") != mtime) {
            if (editing) changed = true else if (!fc.optBoolean("deleted")) load()
        }
    }
    val wrote = Link.last["Wrote"]
    LaunchedEffect(wrote) { if (wrote != null && wrote.str("path") == path) { mtime = wrote.optLong("mtime"); editing = false; changed = false; status = "saved"; load() } }
    val err = Link.last["Error"]
    LaunchedEffect(err) { if (err != null && editing) status = err.str("value") }
    val root = Link.repos.map { it.str("path") }.filter { path.startsWith("$it/") }.maxByOrNull { it.length }
        ?: WS.trees().values.flatten().map { it.str("path") }.filter { path.startsWith("$it/") }.maxByOrNull { it.length }
    LaunchedEffect(blame) { if (blame && root != null) Link.ask("Blame", "Blame", JSONObject().put("repo", root).put("path", path.removePrefix("$root/"))) }
    val bl = Link.last["Blame"]?.takeIf { blame && root != null && it.str("path") == path.removePrefix("$root/") }?.optJSONArray("lines").objs()
    val save = rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.CreateDocument("*/*")) { u ->
        if (u != null) Transfer.download(ctx, path, u)
    }

    val bytes = remember(f) { f?.optJSONArray("data")?.let { d -> ByteArray(d.length()) { d.optInt(it).toByte() } } }
    val text = remember(bytes) { bytes?.let { b -> if (b.take(4096).any { it == 0.toByte() }) null else String(b) } }
    val canEdit = text != null && f?.optBoolean("truncated") == false

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clickable { if (editing) editing = false else close() }, contentAlignment = Alignment.Center) { Ico(if (editing) "x" else "chevron-left", 18.dp) }
            Column(Modifier.weight(1f)) {
                T(path.substringAfterLast('/') + if (editing && draft != text) "  •" else "", H.FG, 13.sp)
                T(path.substringBeforeLast('/').replace(Regex("^/home/[^/]+"), "~"), H.FAINT, 10.sp)
            }
            if (editing) {
                Key("save", primary = true, icon = "save", enabled = Link.up && draft != text, why = "no changes to save") {
                    status = "saving…"
                    Link.msg("WriteFile", JSONObject().put("path", path).put("data", JSONArray().apply { draft.toByteArray().forEach { put(it.toInt() and 0xff) } }).put("expect_mtime", if (changed) JSONObject.NULL else mtime))
                }
                Spacer(Modifier.width(6.dp))
            } else {
                IconKey("pencil", canEdit) { draft = text ?: ""; editing = true; status = "" }
                IconKey("git-commit-horizontal", root != null && text != null, on = blame) { blame = !blame }
                IconKey("copy", text != null) {
                    val t = text ?: ""
                    (ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager)
                        .setPrimaryClip(android.content.ClipData.newPlainText(path.substringAfterLast('/'), t))
                    Link.msg("ClipSet", JSONObject().put("text", t.take(1_000_000))); status = "copied (phone + vm clipboard)"; Link.say(status)
                }
                IconKey("download", f != null && !Transfer.busy) { save.launch(path.substringAfterLast('/')) }
            }
        }
        Divider()
        if (changed) Row(Modifier.fillMaxWidth().background(H.AMBER.copy(alpha = .12f)).padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            T("changed on the vm while you edit", H.AMBER, 11.sp, modifier = Modifier.weight(1f))
            Key("overwrite") { changed = true }
            Spacer(Modifier.width(6.dp))
            Key("reload") { editing = false; changed = false; load() }
        }
        TransferStrip()
        if (status.isNotEmpty()) T(status, if (status.startsWith("refused") || status.contains("rror")) H.RED else H.FAINT, 11.sp, modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp), maxLines = 3)
        when {
            f == null -> Note(if (Link.up) "loading…" else "offline", if (Link.up) H.FAINT else H.AMBER)
            text == null -> Note("binary file, ${human(f.optLong("size"))}. download it to open on the phone")
            editing -> androidx.compose.foundation.text.BasicTextField(
                draft, { draft = it },
                textStyle = androidx.compose.ui.text.TextStyle(color = H.FG, fontFamily = H.Mono, fontSize = 12.sp),
                cursorBrush = androidx.compose.ui.graphics.SolidColor(H.ACCENT),
                modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(10.dp),
            )
            else -> {
                val lines = remember(text) { text.split('\n') }
                Box(Modifier.fillMaxSize().horizontalScroll(rememberScrollState())) {
                    LazyColumn(Modifier.padding(8.dp)) {
                        items(lines.size) { i ->
                            Row {
                                if (blame) {
                                    val b = bl.getOrNull(i)
                                    val same = i > 0 && bl.getOrNull(i - 1)?.str("commit") == b?.str("commit")
                                    T(if (b == null || same) " ".repeat(22) else (b.str("commit").take(7) + " " + b.str("author").take(14)).padEnd(22), if (b?.str("commit") == "00000000") H.AMBER else H.STEEL, 11.sp)
                                }
                                T("%4d ".format(i + 1), H.FAINT, 11.sp)
                                T(lines[i], H.FG, 11.sp)
                            }
                        }
                        if (f.optBoolean("truncated")) item { T("… truncated at 512 KB (download for the rest; editing is off)", H.AMBER, 11.sp) }
                    }
                }
            }
        }
    }
}

@Composable
fun IconKey(icon: String, enabled: Boolean = true, on: Boolean = false, why: String = "not available here yet", onClick: () -> Unit) {
    Box(Modifier.size(48.dp).semantics { selected = on }.clickable { if (enabled) onClick() else Link.say(if (!Link.up) "offline: reconnecting to the vm" else why, bad = !Link.up) }, contentAlignment = Alignment.Center) {
        Ico(icon, 17.dp, when { !enabled -> H.LINE; on -> H.ACCENT; else -> H.MUTED })
    }
}

/** Progress of the one running upload/download, and how the last one ended. */
@Composable
fun TransferStrip() {
    if (Transfer.busy) Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp)) {
        T(Transfer.label + "  " + human(Transfer.done) + if (Transfer.total > 0) " / " + human(Transfer.total) else "", H.FG, 11.sp)
        Box(Modifier.fillMaxWidth().height(2.dp).background(H.LINE)) {
            if (Transfer.total > 0) Box(Modifier.fillMaxWidth((Transfer.done.toFloat() / Transfer.total).coerceIn(0f, 1f)).height(2.dp).background(H.ACCENT))
        }
    } else if (Transfer.result.isNotEmpty()) Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        T(Transfer.result, if (Transfer.result.contains("failed")) H.RED else H.GREEN, 11.sp, modifier = Modifier.weight(1f))
        Box(Modifier.size(28.dp).clickable { Transfer.result = "" }, contentAlignment = Alignment.Center) { Ico("x", 12.dp) }
    }
}

// ------------------------------------------------------------------ git

@Composable
fun GitScreen() {
    val repo = Nav.repo
    LaunchedEffect(repo, Link.up) { if (Link.up && repo.isNotEmpty()) Link.ask("GitStatus", "Git", JSONObject().put("repo", repo)) }
    val g = Link.last["Git"]?.takeIf { it.str("repo") == repo || it.str("repo").isEmpty() }
    var msg by remember { mutableStateOf("") }
    var diff by remember { mutableStateOf<String?>(null) }
    fun act(op: Any) = Link.msg("GitAct", JSONObject().put("repo", repo).put("op", op))
    if (diff != null) { DiffView(repo, diff!!) { diff = null }; return }
    Column(Modifier.fillMaxSize()) {
        Head(Nav.repoName(), g?.let { "${it.str("branch")}  →  ${it.str("upstream").ifEmpty { "no upstream" }}  ↑${it.optInt("ahead")} ↓${it.optInt("behind")}" } ?: "") {
            Key("", icon = "refresh-cw") { Link.ask("GitStatus", "Git", JSONObject().put("repo", repo)) }
        }
        when {
            repo.isEmpty() -> Note("pick a workspace from the menu")
            !Link.up && g == null -> Offline()
            g == null -> Note("loading…")
            else -> {
                val files = g.optJSONArray("files").objs()
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Field(msg, { msg = it }, "commit message", singleLine = false, minHeight = 56.dp)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Key("stage all", enabled = files.isNotEmpty(), why = "nothing changed") { act("StageAll") }
                        Key("commit", primary = true, enabled = msg.isNotBlank() && files.any { it.str("staged").isNotBlank() }, why = "stage files and write a message first") {
                            act(JSONObject().put("Commit", JSONObject().put("message", msg.trim()))); msg = ""
                        }
                        Key("pull", icon = "arrow-down") { act("Pull") }
                        Key("push", icon = "arrow-up") { act("Push") }
                    }
                    Link.last["Done"]?.let { T("✓ " + it.str("what"), H.GREEN, 11.sp) }
                }
                Divider()
                if (files.isEmpty()) Note("clean, nothing to commit", H.GREEN, "check")
                LazyColumn {
                    items(files, key = { it.str("path") }) { f ->
                        val st = f.str("staged").trim(); val un = f.str("unstaged").trim()
                        Row(Modifier.fillMaxWidth().clickable { diff = f.str("path") }.padding(horizontal = 14.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                            T(st.ifEmpty { " " }, H.GREEN, 12.sp, modifier = Modifier.width(14.dp))
                            T(un.ifEmpty { " " }, H.AMBER, 12.sp, modifier = Modifier.width(18.dp))
                            Column(Modifier.weight(1f)) {
                                T(f.str("path").substringAfterLast('/'), H.FG, 12.5.sp)
                                val dir = f.str("path").substringBeforeLast('/', "")
                                if (dir.isNotEmpty()) T(dir, H.FAINT, 10.sp)
                            }
                            T("+${f.optInt("added")}", H.GREEN, 11.sp); T(" −${f.optInt("removed")}", H.RED, 11.sp)
                            Spacer(Modifier.width(8.dp))
                            Box(Modifier.size(32.dp).clickable {
                                val p = JSONArray().put(f.str("path"))
                                act(if (st.isNotEmpty() && un.isEmpty()) JSONObject().put("Unstage", p) else JSONObject().put("Stage", p))
                            }, contentAlignment = Alignment.Center) { Ico(if (st.isNotEmpty() && un.isEmpty()) "x" else "plus", 14.dp) }
                        }
                        Divider()
                    }
                }
            }
        }
    }
}

@Composable
private fun DiffView(repo: String, path: String, close: () -> Unit) {
    androidx.activity.compose.BackHandler { close() }
    var staged by remember { mutableStateOf(false) }
    LaunchedEffect(path, staged) { Link.ask("GitDiff", "GitDiff", JSONObject().put("repo", repo).put("path", path).put("staged", staged)) }
    val d = Link.last["GitDiff"]?.takeIf { it.str("path") == path }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clickable(onClick = close), contentAlignment = Alignment.Center) { Ico("chevron-left", 18.dp) }
            T(path, H.FG, 13.sp, modifier = Modifier.weight(1f))
            Key(if (staged) "staged" else "working", primary = staged) { staged = !staged }
            Spacer(Modifier.width(8.dp))
        }
        Divider()
        val fd = d?.optJSONObject("diff")
        when {
            d == null -> Note("loading…")
            fd == null -> Note("no ${if (staged) "staged" else "unstaged"} changes")
            else -> DiffBody(fd)
        }
    }
}

/** FileDiff { path, hunks: [{ header, lines: [{ kind, text }] }] } in whatever shape the server sends. */
@Composable
fun DiffBody(fd: JSONObject) {
    val rows = remember(fd) {
        val out = ArrayList<Pair<Char, String>>()
        for (h in fd.optJSONArray("hunks").objs()) {
            out.add('@' to h.str("header"))
            val ls = h.optJSONArray("lines") ?: JSONArray()
            for (i in 0 until ls.length()) {
                val l = ls.optJSONArray(i) ?: continue
                out.add((l.optString(0).firstOrNull() ?: ' ') to l.optString(1))
            }
        }
        if (out.isEmpty()) fd.str("patch").split('\n').forEach { out.add((it.firstOrNull() ?: ' ') to it.drop(1)) }
        out
    }
    Box(Modifier.fillMaxSize().horizontalScroll(rememberScrollState())) {
        LazyColumn(Modifier.padding(vertical = 4.dp)) {
            items(rows.size) { i ->
                val (k, t) = rows[i]
                val c = when (k) { '+' -> H.GREEN; '-' -> H.RED; '@' -> H.STEEL; else -> H.MUTED }
                Row(Modifier.background(when (k) { '+' -> H.GREEN.copy(alpha = .07f); '-' -> H.RED.copy(alpha = .07f); else -> H.BG }).padding(horizontal = 8.dp)) {
                    T(if (k == '@') "" else "$k ", c, 11.sp); T(t, if (k == '@') H.FAINT else c, 11.sp)
                }
            }
        }
    }
}

// ------------------------------------------------------------------ preview

/** Ports to preview plus the artifacts Claude made (herd-serve through the tunnel). */
@Composable
fun PreviewScreen() {
    LaunchedEffect(Link.up) { if (Link.up && Link.artifactsState == "idle") Link.loadArtifacts() }
    Column(Modifier.fillMaxSize()) {
        Head("preview", "ports and artifacts") { Key("", icon = "refresh-cw") { Link.loadArtifacts() } }
        LazyColumn {
            item { Box(Modifier.padding(12.dp)) { Ports() } }
            item { Box(Modifier.padding(horizontal = 12.dp)) { JupyterPanel() } }
            item { Label("artifacts, last 30 days", Modifier.padding(start = 14.dp, top = 4.dp, bottom = 4.dp)) }
            when {
                !Link.up && Link.artifacts.isEmpty() -> item { Offline() }
                Link.artifactsState == "loading" -> item { Note("loading…") }
                Link.artifacts.isEmpty() -> item { Note("nothing made yet") }
            }
            items(Link.artifacts, key = { it.str("rel") }) { a ->
                Row1(
                    a.str("rel").substringAfterLast('/'), sub = a.str("project") + "  ·  " + human(a.optLong("size")),
                    icon = when (a.str("kind")) { "image" -> "image"; "html", "web" -> "globe"; "pdf" -> "file-text"; else -> fileIcon(a.str("rel")) },
                    trailing = ago(a.optLong("mtime")),
                ) {
                    val rel = a.str("rel")
                    kotlin.concurrent.thread {
                        val u = Link.artifactUrl(rel)
                        android.os.Handler(android.os.Looper.getMainLooper()).post {
                            if (u != null) Nav.web = rel.substringAfterLast('/') to u else Link.lastError = "couldn't reach the file viewer"
                        }
                    }
                }
            }
        }
    }
}

/** JupyterLab on the VM (rooted at ~/work), opened here through the tunnel. */
@Composable
fun JupyterPanel() {
    var asked by remember { mutableStateOf(false) }
    val j = Link.last["Jupyter"]
    LaunchedEffect(j) {
        if (asked && j != null) {
            asked = false
            val port = j.optInt("port"); val url = j.str("url")
            kotlin.concurrent.thread {
                val p = Link.forward(port)
                android.os.Handler(android.os.Looper.getMainLooper()).post {
                    if (p > 0) Nav.web = "jupyter" to url.replace("127.0.0.1:$port", "127.0.0.1:$p").replace("localhost:$port", "127.0.0.1:$p")
                    else Link.lastError = "couldn't open a tunnel to jupyter"
                }
            }
        }
    }
    Panel(title = "notebooks", sub = "jupyterlab on the vm") {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            T(if (asked) "starting jupyter… (first start takes a few seconds)" else "open ${Nav.repoName()} in jupyterlab", H.MUTED, 12.sp, modifier = Modifier.weight(1f), maxLines = 2)
            Key("open", primary = true, icon = "book-open", enabled = Link.up && !asked) {
                asked = true; Link.ask("Jupyter", "Jupyter", JSONObject().put("path", Nav.repo.ifEmpty { "/home/herd/work" }))
            }
        }
    }
}

// ------------------------------------------------------------------ client (HTTP + DB)

@Composable
fun ClientScreen() {
    var mode by remember { mutableStateOf("http") }
    var method by remember { mutableStateOf("GET") }
    var url by remember { mutableStateOf("http://127.0.0.1:3000/") }
    var body by remember { mutableStateOf("") }
    var db by remember { mutableStateOf("") }
    var sql by remember { mutableStateOf("select 1") }
    Page {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Key("http", primary = mode == "http", icon = "globe") { mode = "http" }
            Key("database", primary = mode == "db", icon = "database") { mode = "db" }
        }
        if (mode == "http") {
            Panel(title = "request", sub = "sent from the vm") {
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (m in listOf("GET", "POST", "PUT", "PATCH", "DELETE")) Key(m, primary = method == m) { method = m }
                }
                Field(url, { url = it }, "url")
                if (method != "GET") Field(body, { body = it }, "body", singleLine = false, minHeight = 80.dp)
                Key("send", primary = true, icon = "send", enabled = Link.up && url.isNotBlank(), why = "type a url first") {
                    val b = JSONArray(); body.toByteArray().forEach { b.put(it.toInt() and 0xff) }
                    val h = JSONArray(); if (body.trimStart().startsWith("{")) h.put(JSONArray().put("content-type").put("application/json"))
                    Link.ask("Http", "HttpResp", JSONObject().put("id", Link.id()).put("method", method).put("url", url.trim()).put("headers", h).put("body", b).put("timeout_ms", 30000))
                }
            }
            Link.last["HttpResp"]?.let { r ->
                Panel(title = "response", sub = "${r.optInt("status")} · ${r.optInt("ms")} ms") {
                    if (!r.isNull("error")) T(r.str("error"), H.RED, 12.sp, maxLines = 6)
                    for (h in (r.optJSONArray("headers") ?: JSONArray()).let { a -> (0 until a.length()).map { a.optJSONArray(it) } }.take(12))
                        T("${h?.optString(0)}: ${h?.optString(1)}", H.FAINT, 10.5.sp)
                    T(bytesText(r.optJSONArray("body")), H.FG, 11.sp, maxLines = Int.MAX_VALUE)
                }
            }
        } else {
            Panel(title = "query", sub = "sqlite path or postgres:// url") {
                Field(db, { db = it }, "~/work/app/dev.db or postgres://…")
                Field(sql, { sql = it }, "sql", singleLine = false, minHeight = 80.dp)
                Key("run", primary = true, icon = "play", enabled = Link.up && db.isNotBlank() && sql.isNotBlank(), why = "pick a database and type sql first") {
                    Link.ask("DbQuery", "DbResult", JSONObject().put("id", Link.id()).put("db", db.trim()).put("sql", sql).put("max_rows", 500))
                }
            }
            Link.last["DbResult"]?.let { r ->
                Panel(title = "result", sub = "${r.optJSONArray("rows")?.length() ?: 0} rows · ${r.optInt("ms")} ms") {
                    if (!r.isNull("error")) T(r.str("error"), H.RED, 12.sp, maxLines = 6)
                    val cols = r.optJSONArray("columns") ?: JSONArray()
                    Column(Modifier.horizontalScroll(rememberScrollState())) {
                        Row { for (i in 0 until cols.length()) T(cols.optString(i), H.STEEL, 11.sp, FontWeight.SemiBold, Modifier.width(120.dp)) }
                        val rows = r.optJSONArray("rows") ?: JSONArray()
                        for (i in 0 until minOf(rows.length(), 200)) Row {
                            val row = rows.optJSONArray(i) ?: JSONArray()
                            for (j in 0 until row.length()) T(if (row.isNull(j)) "null" else row.optString(j), if (row.isNull(j)) H.FAINT else H.FG, 11.sp, modifier = Modifier.width(120.dp))
                        }
                    }
                }
            }
        }
    }
}

fun bytesText(a: JSONArray?): String {
    if (a == null) return ""
    val b = ByteArray(minOf(a.length(), 64 * 1024)) { a.optInt(it).toByte() }
    return String(b)
}

// ------------------------------------------------------------------ procs

@Composable
fun ProcsScreen() {
    DisposableEffect(Link.up) {
        if (Link.up) Link.msg("Watch", JSONObject().put("procs", true).put("units", false))
        onDispose { if (Link.up) Link.msg("Watch", JSONObject().put("procs", false).put("units", false)) }
    }
    var filter by remember { mutableStateOf("") }
    var sel by remember { mutableStateOf<JSONObject?>(null) }
    Column(Modifier.fillMaxSize()) {
        Head("processes", "${Link.procs.size} running")
        Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.weight(1f)) { Field(filter, { filter = it }, "filter") }
            Key("cpu", primary = Nav.procSort == "cpu", needsVm = false) { Nav.procSort = "cpu" }
            Key("mem", primary = Nav.procSort == "mem", needsVm = false) { Nav.procSort = "mem" }
        }
        val ps = Link.procs.filter { filter.isBlank() || it.str("command").contains(filter, true) }
            .sortedByDescending { if (Nav.procSort == "mem") it.optLong("mem").toDouble() else it.optDouble("cpu") }
        if (ps.isEmpty()) Note(if (Link.up) "loading…" else "offline")
        LazyColumn {
            items(ps, key = { it.optInt("pid") }) { p ->
                Row1(
                    procName(p.str("command")).take(60), sub = "pid ${p.optInt("pid")}  ·  ${p.str("user")}  ·  ${human(p.optLong("mem"))}",
                    trailing = "%.1f%%".format(p.optDouble("cpu") * 100), trailingColor = if (p.optDouble("cpu") > .5) H.AMBER else H.STEEL,
                    selected = sel?.optInt("pid") == p.optInt("pid"),
                ) { sel = if (sel?.optInt("pid") == p.optInt("pid")) null else p }
                if (sel?.optInt("pid") == p.optInt("pid")) Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    T(p.str("command"), H.FAINT, 10.5.sp, maxLines = 4)
                    if (p.optBoolean("protected") || p.optBoolean("locked")) T("protected, bramble won't signal this one", H.AMBER, 11.sp)
                    else Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        fun sig(s: String, force: Boolean = false) = Link.msg("Signal", JSONObject().put("pid", p.optInt("pid")).put("signal", s).put("force", force))
                        Key("stop (TERM)") { sig("Term") }
                        Key("kill", danger = true) { sig("Kill", true) }
                        Key("pause") { sig("Stop") }
                        Key("resume") { sig("Cont") }
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ services

@Composable
fun ServicesScreen() {
    DisposableEffect(Link.up) {
        if (Link.up) Link.msg("Watch", JSONObject().put("procs", false).put("units", true))
        onDispose { if (Link.up) Link.msg("Watch", JSONObject().put("procs", false).put("units", false)) }
    }
    var sel by remember { mutableStateOf("") }
    Column(Modifier.fillMaxSize()) {
        Head("services", "systemd units")
        val us = Link.units.sortedWith(compareBy({ it.str("active") != "failed" }, { it.str("scope") }, { it.str("name") }))
        if (us.isEmpty()) Note(if (Link.up) "loading…" else "offline")
        LazyColumn {
            items(us, key = { it.str("scope") + it.str("name") }) { u ->
                val a = u.str("active")
                Row1(
                    u.str("name"), sub = u.str("description"),
                    pip = when (a) { "active" -> H.GREEN; "failed" -> H.RED; "activating", "reloading" -> H.AMBER; else -> H.FAINT },
                    trailing = "${u.str("scope").lowercase()} · ${u.str("sub")}", selected = sel == u.str("name"),
                ) { sel = if (sel == u.str("name")) "" else u.str("name") }
                if (sel == u.str("name")) Row(Modifier.padding(14.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    fun op(o: String) = Link.msg("UnitAction", JSONObject().put("unit", u.str("name")).put("scope", u.str("scope")).put("action", o))
                    if (u.optBoolean("controllable")) {
                        Key("restart", icon = "rotate-cw") { op("Restart") }
                        Key("start", icon = "play") { op("Start") }
                        Key("stop", icon = "square", danger = true) { op("Stop") }
                    }
                    Key("logs", icon = "scroll-text") { LogsState.source = (if (u.str("scope") == "System") "system:" else "unit:") + u.str("name"); Nav.go(Tab.Logs) }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ logs

object LogsState { var source by mutableStateOf("unit:brambled.service"); var gen by mutableIntStateOf(0) }

@Composable
fun LogsScreen() {
    var src by remember { mutableStateOf(LogsState.source) }
    var id by remember { mutableStateOf<Int?>(null) }
    DisposableEffect(LogsState.source, LogsState.gen, Link.up) {
        src = LogsState.source
        if (Link.up) id = Link.tail(LogsState.source)
        onDispose { id?.let { Link.tailStop(it) } }
    }
    Column(Modifier.fillMaxSize()) {
        Head("logs", "follows live") {}
        Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Field(src, { src = it }, "unit:NAME, system:NAME or a file path", Modifier.weight(1f))
            Spacer(Modifier.width(6.dp))
            Key("tail", primary = true, enabled = Link.up) { LogsState.source = src.trim(); LogsState.gen++; Link.say("tailing " + src.trim()) }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 10.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (s in listOf("unit:brambled.service", "unit:herd-serve.service", "system:ssh.service", "~/.local/state/bramble/brambled.log"))
                Key(s.substringAfter(':').substringAfterLast('/'), primary = LogsState.source == s) { LogsState.source = s }
        }
        Spacer(Modifier.height(8.dp))
        val text = id?.let { Link.streams[it] } ?: ""
        val done = id?.let { Link.streamDone[it] }
        val lines = remember(text) { text.trimEnd('\n').split('\n') }
        val st = rememberLazyListState()
        LaunchedEffect(lines.size) { if (lines.isNotEmpty()) st.scrollToItem(lines.size - 1) }
        when {
            !Link.up && text.isEmpty() -> Offline()
            text.isEmpty() && done == null -> Note("waiting for lines…")
            else -> LazyColumn(Modifier.fillMaxSize().background(H.BG).padding(horizontal = 8.dp), state = st) {
                items(lines.size) { i ->
                    val l = lines[i]
                    T(l, when { l.contains("error", true) || l.contains("fail", true) -> H.RED; l.contains("warn", true) -> H.AMBER; else -> H.FG }, 10.5.sp, maxLines = 6)
                }
                if (done != null) item { T("— $done", H.FAINT, 10.5.sp) }
            }
        }
    }
}

// ------------------------------------------------------------------ PRs

@Composable
fun PrsScreen() {
    val repo = Nav.repo
    var open by remember(repo) { mutableStateOf<Int?>(null) }
    LaunchedEffect(repo, Link.up) { if (Link.up && repo.isNotEmpty()) Link.ask("Prs", "Prs", JSONObject().put("repo", repo)) }
    if (open != null) { PrDetail(repo, open!!) { open = null }; return }
    val prs = Link.last["Prs"]
    Column(Modifier.fillMaxSize()) {
        Head("pull requests", Nav.repoName()) { Key("", icon = "refresh-cw") { Link.ask("Prs", "Prs", JSONObject().put("repo", repo)) } }
        val items = prs?.optJSONArray("items").objs()
        when {
            repo.isEmpty() -> Note("pick a workspace from the menu")
            !Link.up && prs == null -> Offline()
            prs == null -> Note(if (Link.last["Error"] != null) Link.last["Error"]!!.str("value") else "loading…")
            items.isEmpty() -> Note("no open pull requests")
        }
        LazyColumn {
            items(items, key = { it.optInt("number") }) { p ->
                Row1(
                    "#${p.optInt("number")}  ${p.str("title")}", sub = "${p.str("author")}  ·  ${p.str("head")} → ${p.str("base")}  ·  +${p.optInt("additions")} −${p.optInt("deletions")}",
                    icon = "git-pull-request", iconColor = if (p.optBoolean("draft")) H.FAINT else H.GREEN,
                    trailing = p.str("checks").lowercase(), trailingColor = when (p.str("checks").lowercase()) { "pass", "success" -> H.GREEN; "fail", "failure" -> H.RED; else -> H.AMBER },
                ) { open = p.optInt("number") }
            }
        }
    }
}

@Composable
private fun PrDetail(repo: String, n: Int, close: () -> Unit) {
    androidx.activity.compose.BackHandler { close() }
    LaunchedEffect(n) { Link.ask("PrGet", "PrDetail", JSONObject().put("repo", repo).put("number", n)) }
    val d = Link.last["PrDetail"]?.takeIf { it.optJSONObject("pr")?.optInt("number") == n }
    var note by remember { mutableStateOf("") }
    var tab by remember { mutableStateOf("overview") }
    fun act(a: Any) = Link.msg("PrAct", JSONObject().put("repo", repo).put("number", n).put("action", a))
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clickable(onClick = close), contentAlignment = Alignment.Center) { Ico("chevron-left", 18.dp) }
            T("#$n  " + (d?.optJSONObject("pr")?.str("title") ?: ""), H.FG, 13.sp, modifier = Modifier.weight(1f))
        }
        Divider()
        if (d == null) { Note("loading…"); return }
        Row(Modifier.padding(10.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (t in listOf("overview", "diff")) Key(t, primary = tab == t) { tab = t }
        }
        if (tab == "diff") {
            val rows = d.str("diff")
            DiffBody(JSONObject().put("patch", rows))
            return
        }
        Page {
            T(d.str("body").ifEmpty { "no description" }, H.MUTED, 12.sp, maxLines = 40)
            Link.last["PrDone"]?.let { T((if (it.optBoolean("ok")) "✓ " else "✗ ") + it.str("msg"), if (it.optBoolean("ok")) H.GREEN else H.RED, 11.sp, maxLines = 4) }
            Panel(title = "checks") {
                val cs = d.optJSONArray("checks").objs()
                if (cs.isEmpty()) T("none", H.FAINT, 11.sp)
                for (c in cs) Row(verticalAlignment = Alignment.CenterVertically) {
                    Pip(when (c.str("state").lowercase()) { "success", "pass" -> H.GREEN; "failure", "fail" -> H.RED; else -> H.AMBER }); Spacer(Modifier.width(8.dp))
                    T(c.str("name"), H.FG, 11.5.sp, modifier = Modifier.weight(1f)); T(c.str("state").lowercase(), H.FAINT, 10.5.sp)
                }
            }
            Panel(title = "review") {
                Field(note, { note = it }, "comment", singleLine = false, minHeight = 64.dp)
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Key("comment", enabled = note.isNotBlank(), why = "write a comment first") { act(JSONObject().put("Comment", JSONObject().put("body", note))); note = "" }
                    Key("approve", primary = true) { act(JSONObject().put("Approve", JSONObject().put("body", note))); note = "" }
                    Key("request changes", danger = true, enabled = note.isNotBlank(), why = "write what to change first") { act(JSONObject().put("RequestChanges", JSONObject().put("body", note))); note = "" }
                    Key("checkout") { act("Checkout") }
                }
            }
            Panel(title = "comments") {
                val cs = d.optJSONArray("comments").objs()
                if (cs.isEmpty()) T("none yet", H.FAINT, 11.sp)
                for (c in cs) Column {
                    T(c.str("author") + (if (!c.isNull("path")) "  ·  ${c.str("path")}:${c.optInt("line")}" else "") + "  ·  ${c.str("state").lowercase()}", H.STEEL, 10.5.sp)
                    T(c.str("body"), H.FG, 11.5.sp, maxLines = 30)
                    Spacer(Modifier.height(6.dp))
                }
            }
        }
    }
}

// ------------------------------------------------------------------ search

@Composable
fun SearchScreen() {
    var q by remember { mutableStateOf("") }
    var content by remember { mutableStateOf(true) }
    val r = Link.last["SearchResults"]
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Field(q, { q = it }, "search ${Nav.repoName()}", Modifier.weight(1f))
            Spacer(Modifier.width(6.dp))
            Key(if (content) "text" else "names", primary = content) { content = !content }
            Spacer(Modifier.width(6.dp))
            Key("", icon = "search", primary = true, enabled = q.isNotBlank() && Link.up, why = "type what to search for") {
                Link.ask("Search", "SearchResults", JSONObject().put("root", Nav.repo.ifEmpty { "~" }).put("query", q.trim()).put("content", content).put("max", 300))
            }
        }
        Divider()
        val hits = r?.optJSONArray("hits").objs()
        when {
            r == null && q.isBlank() -> Note("search file names or contents with ripgrep")
            r == null -> Note("searching…")
            hits.isEmpty() -> Note("no matches")
        }
        LazyColumn {
            items(hits.size) { i ->
                val h = hits[i]
                val rel = h.str("path").removePrefix(r!!.str("root")).trimStart('/')
                Row1(
                    rel + (if (!h.isNull("line")) ":${h.optInt("line")}" else ""), sub = h.str("text").trim(),
                    icon = fileIcon(rel),
                ) { Nav.file = h.str("path").let { if (it.startsWith("/")) it else r.str("root").trimEnd('/') + "/" + it } }
            }
            if (r?.optBoolean("truncated") == true) item { Note("first 300 shown", H.AMBER) }
        }
    }
}

// ------------------------------------------------------------------ pair + settings

/** On a phone already paired: how to pair another device, and who this is. */
@Composable
fun PairInfoScreen() {
    val ctx = LocalContext.current
    Page {
        Panel(title = "this phone") {
            T(Link.name(), H.FG, 13.sp)
            T("paired with ${Link.server}", H.FAINT, 11.sp)
            T("device id " + remember { runCatching { Core.deviceId(ctx.filesDir.absolutePath).take(16) }.getOrDefault("?") }, H.FAINT, 10.5.sp)
        }
        Panel(title = "pair another device") {
            T("Make a one-use link here and open it on the other device, or show its QR from the Mac (⌘K → Pair phone).", H.MUTED, 12.sp, maxLines = 4)
            Key("make link", primary = true, icon = "link", enabled = Link.up) { Link.askUnit("PairLink", "PairLink") }
            Link.last["PairLink"]?.let { p ->
                val clip = androidx.compose.ui.platform.LocalClipboardManager.current
                T(p.str("link"), H.FG, 10.5.sp, maxLines = 4)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Key("copy", icon = "copy") { clip.setText(androidx.compose.ui.text.AnnotatedString(p.str("link"))); Link.say("link copied") }
                    Key("share", icon = "send") {
                        ctx.startActivity(android.content.Intent.createChooser(android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain").putExtra(android.content.Intent.EXTRA_TEXT, p.str("link")), "pair link"))
                    }
                }
                T("expires in ${((p.optLong("expires") - System.currentTimeMillis() / 1000) / 60).coerceAtLeast(0)} min", H.FAINT, 10.5.sp)
            }
        }
    }
}

@Composable
fun SettingsScreen() {
    val ctx = LocalContext.current
    Page {
        Panel(title = "connection") {
            T(Link.server, H.FG, 12.sp)
            T("protocol v${Link.serverVersion}" + (Link.health?.let { "  ·  up ${uptime(it.optLong("uptime_s"))}  ·  ${it.optInt("clients")} clients" } ?: ""), H.FAINT, 10.5.sp)
            if (Link.lastError.isNotEmpty()) T("last error: " + Link.lastError, H.RED, 10.5.sp, maxLines = 4)
            T(Link.diag(), H.FAINT, 10.5.sp, maxLines = 6)
            Key("copy report", icon = "copy", needsVm = false) {
                (ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager)
                    .setPrimaryClip(android.content.ClipData.newPlainText("bramble report", Link.report(ctx)))
                Link.say("report copied, paste it to Claude")
            }
            Key("forget this vm", danger = true, icon = "log-out") { Link.forget(ctx) }
        }
        AccountsPanel()
        PushPanel()
        DevicesPanel()
        Panel(title = "other devices") {
            T("offer to continue what another device (the Mac) had open", H.FAINT, 11.sp)
            Key(if (WS.restoreOn) "continue banner: on" else "continue banner: off", primary = WS.restoreOn, needsVm = false) {
                WS.restoreOn = !WS.restoreOn
                ctx.getSharedPreferences("bramble", 0).edit().putBoolean("restoreOn", WS.restoreOn).apply()
                if (!WS.restoreOn) WS.restoreOffer = null
            }
        }
        Panel(title = "notifications") {
            if (Link.notes.isEmpty()) T("none yet", H.FAINT, 11.sp)
            for (n in Link.notes.take(20)) Column(Modifier.clickable { n.str("tmux").takeIf { it.isNotEmpty() }?.let { Link.attach(it) } }) {
                T(n.str("title"), H.FG, 12.sp); T(n.str("body"), H.FAINT, 10.5.sp, maxLines = 3)
            }
        }
        T("bramble ${BuildConfig.VERSION_NAME}", H.FAINT, 10.5.sp)
    }
}

/** v26: Claude accounts on the VM (secrets stay there). Add, log in, rename, remove. */
@Composable
fun AccountsPanel() {
    val ctx = LocalContext.current
    var id by remember { mutableStateOf("") }
    var edit by remember { mutableStateOf<String?>(null) }
    var label by remember { mutableStateOf("") }
    Panel(title = "accounts") {
        if (Link.serverVersion in 1..25) { T("update the vm server to use accounts (needs v26)", H.FAINT, 11.sp); return@Panel }
        if (Link.accounts.isEmpty()) T(if (Link.up) "loading…" else "offline", H.FAINT, 11.sp)
        for (a in Link.accounts) {
            val aid = a.str("id")
            val n = a.optJSONArray("sessions")?.length() ?: 0
            Row1(
                a.str("label").ifEmpty { aid },
                sub = listOf(a.str("email"), a.str("plan"), if (a.optBoolean("logged_in")) "" else "not logged in", if (n > 0) "$n running" else "", if (a.optBoolean("limited")) "limit hit" else "")
                    .filter { it.isNotEmpty() }.joinToString("  ·  "),
                icon = "users", pip = if (!a.optBoolean("logged_in")) H.FAINT else if (a.optBoolean("limited")) H.AMBER else H.GREEN,
                selected = edit == aid,
            ) { edit = if (edit == aid) null else aid; label = a.str("label") }
            if (edit == aid) Column(Modifier.padding(start = 14.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Field(label, { label = it }, "label", Modifier.weight(1f))
                    Key("save", enabled = label.isNotBlank(), why = "type a label") { Link.msg("AccountLabel", JSONObject().put("id", aid).put("label", label)); edit = null }
                }
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Key(if (a.optBoolean("logged_in")) "log in again" else "log in", primary = !a.optBoolean("logged_in"), icon = "link") { Link.msg("AccountLogin", JSONObject().put("id", aid)) }
                    if (aid != "default") Key("remove", danger = true, icon = "trash", enabled = n == 0, why = "switch its sessions to another account first") {
                        Link.msg("AccountRemove", JSONObject().put("id", aid)); edit = null
                    }
                }
            }
        }
        Label("add an account")
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Field(id, { id = it.lowercase().filter { c -> c.isLetterOrDigit() || c == '-' }.take(24) }, "name, e.g. work", Modifier.weight(1f))
            Key("add + log in", primary = true, icon = "plus", enabled = id.isNotBlank() && Link.accounts.none { it.str("id") == id }, why = "type a new name") {
                Link.msg("AccountAdd", JSONObject().put("id", id).put("label", id)); id = ""
            }
        }
        Link.loginUrl?.let { u ->
            Note("log in to ${u.str("id")}: open the link, sign in, then paste the code into the login session", H.ACCENT, "link")
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Key("open link", primary = true, icon = "external-link", needsVm = false) {
                    runCatching { ctx.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(u.str("url")))) }
                }
                Key("copy link", icon = "copy", needsVm = false) {
                    (ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager)
                        .setPrimaryClip(android.content.ClipData.newPlainText("login", u.str("url"))); Link.say("link copied")
                }
                Key("paste code", icon = "square-terminal") { Link.attach(u.str("tmux")); Nav.go(Tab.Live); Link.loginUrl = null }
            }
        }
    }
}
