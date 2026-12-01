package dev.bramble.app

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
        Head("live", "${Link.tmux.size} sessions · ${Link.runs.count { it.optBoolean("alive") }} runs")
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
    Column(Modifier.fillMaxSize()) {
        Head(path.replace(Regex("^/home/[^/]+"), "~"), "files") {
            Key("up", icon = "arrow-up", enabled = path.count { it == '/' } > 1) { path = path.substringBeforeLast('/') }
            Key("", icon = "refresh-cw") { Link.ask("ListDir", "Dir", JSONObject().put("path", path)) }
        }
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

/** Read-only file viewer (first 512 KB), with line numbers. */
@Composable
fun FileView(path: String, close: () -> Unit) {
    androidx.activity.compose.BackHandler { close() }
    LaunchedEffect(path) { Link.ask("ReadFile", "File", JSONObject().put("path", path).put("max", 512 * 1024)) }
    val f = Link.last["File"]?.takeIf { it.str("path") == path }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clickable(onClick = close), contentAlignment = Alignment.Center) { Ico("chevron-left", 18.dp) }
            Column(Modifier.weight(1f)) {
                T(path.substringAfterLast('/'), H.FG, 13.sp)
                T(path.substringBeforeLast('/').replace(Regex("^/home/[^/]+"), "~"), H.FAINT, 10.sp)
            }
            if (f != null) T(human(f.optLong("size")) + "  ", H.FAINT, 11.sp)
        }
        Divider()
        when {
            f == null -> Note(if (Link.up) "loading…" else "offline", if (Link.up) H.FAINT else H.AMBER)
            else -> {
                val d = f.optJSONArray("data")
                val bytes = ByteArray(d?.length() ?: 0) { d!!.optInt(it).toByte() }
                val text = remember(f) { if (bytes.take(4096).count { it == 0.toByte() } > 0) null else String(bytes) }
                if (text == null) Note("binary file, ${human(f.optLong("size"))}")
                else {
                    val lines = remember(text) { text.split('\n') }
                    Box(Modifier.fillMaxSize().horizontalScroll(rememberScrollState())) {
                        LazyColumn(Modifier.padding(8.dp)) {
                            items(lines.size) { i ->
                                Row {
                                    T("%4d ".format(i + 1), H.FAINT, 11.sp)
                                    T(lines[i], H.FG, 11.sp)
                                }
                            }
                            if (f.optBoolean("truncated")) item { T("… truncated at 512 KB", H.AMBER, 11.sp) }
                        }
                    }
                }
            }
        }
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
                        Key("stage all", enabled = files.isNotEmpty()) { act("StageAll") }
                        Key("commit", primary = true, enabled = msg.isNotBlank() && files.any { it.str("staged").isNotBlank() }) {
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
                Key("send", primary = true, icon = "send", enabled = Link.up && url.isNotBlank()) {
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
                Key("run", primary = true, icon = "play", enabled = Link.up && db.isNotBlank() && sql.isNotBlank()) {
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
        Box(Modifier.padding(10.dp)) { Field(filter, { filter = it }, "filter") }
        val ps = Link.procs.filter { filter.isBlank() || it.str("command").contains(filter, true) }.sortedByDescending { it.optDouble("cpu") }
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

object LogsState { var source by mutableStateOf("unit:brambled.service") }

@Composable
fun LogsScreen() {
    var src by remember { mutableStateOf(LogsState.source) }
    var id by remember { mutableStateOf<Int?>(null) }
    DisposableEffect(LogsState.source, Link.up) {
        src = LogsState.source
        if (Link.up) id = Link.tail(LogsState.source)
        onDispose { id?.let { Link.tailStop(it) } }
    }
    Column(Modifier.fillMaxSize()) {
        Head("logs", "follows live") {}
        Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Field(src, { src = it }, "unit:NAME, system:NAME or a file path", Modifier.weight(1f))
            Spacer(Modifier.width(6.dp))
            Key("tail", primary = true, enabled = Link.up) { LogsState.source = src.trim() }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 10.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (s in listOf("unit:brambled.service", "unit:herd-serve.service", "system:ssh.service", "~/.local/state/bramble/brambled.log"))
                Key(s.substringAfter(':').substringAfterLast('/')) { LogsState.source = s }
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
                    Key("comment", enabled = note.isNotBlank()) { act(JSONObject().put("Comment", JSONObject().put("body", note))); note = "" }
                    Key("approve", primary = true) { act(JSONObject().put("Approve", JSONObject().put("body", note))); note = "" }
                    Key("request changes", danger = true, enabled = note.isNotBlank()) { act(JSONObject().put("RequestChanges", JSONObject().put("body", note))); note = "" }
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
            Key("", icon = "search", primary = true, enabled = q.isNotBlank() && Link.up) {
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
            Key("make link", primary = true, icon = "link", enabled = Link.up) { Link.ask("PairLink", "PairLink", JSONObject()) }
            Link.last["PairLink"]?.let { p ->
                val clip = androidx.compose.ui.platform.LocalClipboardManager.current
                T(p.str("link"), H.FG, 10.5.sp, maxLines = 4)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Key("copy", icon = "copy") { clip.setText(androidx.compose.ui.text.AnnotatedString(p.str("link"))) }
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
        Panel(title = "terminal") {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    T("join as a viewer", H.FG, 13.sp)
                    T("the phone doesn't shrink sessions other screens are using", H.FAINT, 10.5.sp, maxLines = 2)
                }
                Key(if (Link.viewOnly) "on" else "off", primary = Link.viewOnly) { Link.toggleSize(ctx) }
            }
        }
        Panel(title = "connection") {
            T(Link.server, H.FG, 12.sp)
            T("protocol v${Link.serverVersion}" + (Link.health?.let { "  ·  up ${uptime(it.optLong("uptime_s"))}  ·  ${it.optInt("clients")} clients" } ?: ""), H.FAINT, 10.5.sp)
            if (Link.lastError.isNotEmpty()) T("last error: " + Link.lastError, H.RED, 10.5.sp, maxLines = 4)
            Key("forget this vm", danger = true, icon = "log-out") { Link.forget(ctx) }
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
