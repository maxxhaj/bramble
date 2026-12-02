package dev.bramble.app

import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import org.json.JSONObject

/**
 * Workspaces the way the Mac has them (launch.rs, restore.rs, the sidebar):
 * projects → worktrees → sessions, a launcher (place × who × model), team
 * messaging, and "continue where the other device left off".
 */
object WS {
    val MODELS = listOf("default", "opus", "sonnet", "haiku")
    var launch by mutableStateOf<String?>(null) // prompt to prefill; non-null = sheet open
    var menu by mutableStateOf<JSONObject?>(null) // session the action sheet is for
    var restoreOffer by mutableStateOf<Pair<String, List<String>>?>(null) // from, panes
    var restoreAsked = false
    /** Settings switch: show "the mac had X open" at all (off = phone never looks at other devices). */
    var restoreOn by androidx.compose.runtime.mutableStateOf(true)

    /** Every repo's worktrees, from Worktrees{repo:""}. root -> list */
    fun trees(): Map<String, List<JSONObject>> {
        val o = Link.last["Worktrees"] ?: return emptyMap()
        return o.optJSONArray("repos").objs().associate { it.str("root") to it.optJSONArray("worktrees").objs() }
    }

    /** A session name nobody uses yet (launch.rs free()). */
    fun free(want: String): String {
        val taken = { n: String -> Link.tmux.any { val t = it.str("name"); t == n || t.startsWith("$n-lead") || t.startsWith("$n-w") } }
        return generateSequence(1) { it + 1 }.map { if (it == 1) want else "$want$it" }.first { !taken(it) }
    }

    fun clean(s: String) = s.lowercase().replace(Regex("[^a-z0-9._-]+"), "-").trim('-').take(40).ifEmpty { "ws" }

    private val main = Handler(Looper.getMainLooper())

    /** Type into a session once its agent is up (agy has no prompt argument). */
    fun promptLater(name: String, text: String, ms: Long = 6000) {
        if (text.isBlank()) return
        main.postDelayed({ Link.msg("TmuxPrompt", JSONObject().put("name", name).put("text", text).put("from", Link.name())) }, ms)
    }

    /** Solo or team start, mirroring launch.rs start(). kind: "" shell, Claude, Agy. */
    /** Account slot for the next Claude session from the launcher ("" = default). */
    var account by androidx.compose.runtime.mutableStateOf("")
    fun start(cwd: String, base: String, kind: String, model: Int, team: Int, workerKind: String, prompt: String) {
        val agentCmd = { k: String, m: Int ->
            when (k) {
                "Claude" -> listOf("claude") + (if (m > 0) listOf("--model", MODELS[m]) else emptyList())
                "Agy" -> listOf("agy")
                else -> emptyList()
            }
        }
        if (team == 0) {
            val name = free("$base-${if (kind.isEmpty()) "sh" else kind.lowercase()}")
            val cmd = agentCmd(kind, model).toMutableList()
            if (kind == "Claude" && prompt.isNotBlank()) cmd.add(prompt) else if (kind == "Agy") promptLater(name, prompt)
            Link.newTmux(name, cwd, cmd, if (kind == "Claude") account else "")
        } else {
            val name = free(base)
            fun member(k: String, m: Int) = JSONObject().put("kind", if (k.isEmpty()) JSONObject.NULL else k).put("model", if (m > 0) MODELS[m] else "").put("cwd", "")
            val workers = JSONArray().apply { repeat(team) { put(member(workerKind, if (workerKind == "Claude") model else 0)) } }
            Link.msg("NewTeam2", JSONObject().put("name", name).put("cwd", cwd).put("lead", member(kind.ifEmpty { "Claude" }, model)).put("workers", workers))
            promptLater("$name-lead", prompt, 8000)
            Link.wantOpen = "$name-lead"
        }
        saveLayout()
    }

    /** Which repo/worktree a session lives in: the longest path its cwd starts with. */
    fun home(cwd: String, places: List<String>): String? = places.filter { cwd == it || cwd.startsWith("$it/") }.maxByOrNull { it.length }

    fun team(name: String): List<JSONObject> {
        val base = name.substringBeforeLast("-lead").substringBeforeLast("-w")
        return Link.tmux.filter { val n = it.str("name"); n == "$base-lead" || n.matches(Regex(Regex.escape(base) + "-w\\d+")) }
    }

    /** Same JSON as the Mac's restore.rs layout_json, so either device can pick up. */
    fun saveLayout(focus: String? = Link.wantOpen ?: Link.openTitle.takeIf { it.isNotEmpty() }) {
        if (focus == null || Link.test) return
        val data = JSONObject().put("panes", JSONArray(listOf(focus))).put("focus", focus).toString()
        Link.msg("PutState", JSONObject().put("key", "ws.layout").put("data", data).put("shared", false))
        Link.msg("PutState", JSONObject().put("key", "ws.last").put("data", data).put("shared", true))
    }

    fun onState(o: JSONObject) {
        if (o.str("key") != "ws.last" || !o.optBoolean("shared")) return
        val d = o.optString("data", "").takeIf { it.isNotEmpty() && it != "null" } ?: return
        val v = runCatching { JSONObject(d) }.getOrNull() ?: return
        val panes = v.optJSONArray("panes")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: return
        val alive = panes.filter { p -> Link.tmux.any { it.str("name") == p } }
        if (alive.isNotEmpty() && !o.str("from").startsWith("android")) restoreOffer = o.str("from").ifEmpty { "another device" } to alive
    }
}

/** Sidebar / drawer: projects → worktrees → sessions; long-press for actions. */
@Composable
fun WorkspaceTree(done: () -> Unit) {
    var filter by remember { mutableStateOf("") }
    LaunchedEffect(Link.up) { if (Link.up) Link.msg("Worktrees", JSONObject().put("repo", "")) }
    LaunchedEffect(Link.last["WorktreeDone"]) { if (Link.up) Link.msg("Worktrees", JSONObject().put("repo", "")) }
    val trees = WS.trees()
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Field(filter, { filter = it }, "filter", Modifier.weight(1f))
            Box(Modifier.size(40.dp).clickable { WS.launch = ""; done() }, contentAlignment = Alignment.Center) { Ico("plus", 16.dp, H.ACCENT) }
        }
        Divider()
        val repos = Link.repos.filter { filter.isBlank() || it.str("name").contains(filter, true) }
        val places = repos.map { it.str("path") } + trees.values.flatten().map { it.str("path") }
        LazyColumn(Modifier.weight(1f)) {
            if (!Link.up && repos.isEmpty()) item { Note("offline", H.AMBER, "wifi-off") }
            else if (repos.isEmpty()) item { Note("no repos under ~/work yet") }
            items(repos, key = { it.str("path") }) { r ->
                val path = r.str("path")
                val dirty = r.optInt("dirty")
                Row1(
                    r.str("name"), sub = r.str("branch") + (if (r.optInt("ahead") > 0) "  ↑${r.optInt("ahead")}" else "") + (if (r.optInt("behind") > 0) "  ↓${r.optInt("behind")}" else ""),
                    icon = if (path == Nav.repo) "folder-open" else "folder",
                    iconColor = if (path == Nav.repo) H.ACCENT else H.MUTED,
                    trailing = if (dirty > 0) "±$dirty" else "", trailingColor = H.AMBER,
                    selected = path == Nav.repo,
                ) { Nav.repo = path; done() }
                for (s in Link.tmux.filter { WS.home(it.str("cwd"), places) == path }) SessionLine(s, 18, done)
                for (w in trees[path].orEmpty().filter { !it.optBoolean("main") }) {
                    val wp = w.str("path")
                    Box(Modifier.padding(start = 14.dp)) {
                        Row1(
                            wp.substringAfterLast('/'), sub = w.str("branch").ifEmpty { w.str("head").take(8) },
                            icon = "git-branch", iconColor = if (wp == Nav.repo) H.ACCENT else H.MUTED,
                            selected = wp == Nav.repo,
                            onLong = { WS.menu = JSONObject().put("worktree", wp).put("repo", path) },
                        ) { Nav.repo = wp; done() }
                    }
                    for (s in Link.tmux.filter { WS.home(it.str("cwd"), places) == wp }) SessionLine(s, 32, done)
                }
            }
            val loose = Link.tmux.filter { WS.home(it.str("cwd"), places) == null && (filter.isBlank() || it.str("name").contains(filter, true)) }
            if (loose.isNotEmpty()) {
                item { Label("elsewhere", Modifier.padding(start = 14.dp, top = 10.dp, bottom = 4.dp)) }
                items(loose, key = { "t:" + it.str("name") }) { SessionLine(it, 0, done) }
            }
        }
    }
}

@Composable
private fun SessionLine(s: JSONObject, indent: Int, done: () -> Unit) {
    Box(Modifier.padding(start = indent.dp)) {
        val st = s.str("status")
        Row1(
            s.str("name"),
            sub = listOf(H.statusWord(st), s.str("command")).filter { it.isNotEmpty() }.joinToString("  ·  "),
            icon = when (s.str("agent")) { "Claude" -> "bot"; "Agy" -> "sparkles"; else -> "square-terminal" },
            pip = H.status(st),
            trailing = ago(s.optLong("created")),
            onLong = { WS.menu = s },
        ) { Link.attach(s.str("name")); WS.saveLayout(s.str("name")); done() }
    }
}

/** Long-press actions: session (open, message, team, rename, close) or worktree (remove). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ActionSheet() {
    val m = WS.menu ?: return
    ModalBottomSheet(onDismissRequest = { WS.menu = null }, containerColor = H.PANEL, scrimColor = androidx.compose.ui.graphics.Color.Black.copy(alpha = .6f)) {
        Column(Modifier.padding(horizontal = 14.dp).padding(bottom = 24.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (m.has("worktree")) WorktreeActions(m) else SessionActions(m)
        }
    }
}

@Composable
private fun WorktreeActions(m: JSONObject) {
    val wp = m.str("worktree")
    var sure by remember { mutableStateOf(false) }
    val done = Link.last["WorktreeDone"]
    T(wp.substringAfterLast('/'), H.FG, 15.sp)
    T(wp.replace(Regex("^/home/[^/]+"), "~"), H.FAINT, 11.sp)
    val busy = Link.tmux.filter { it.str("cwd").startsWith(wp) }
    if (busy.isNotEmpty()) Note("${busy.size} session(s) still run here; they keep running in a deleted folder", H.AMBER, "triangle-alert")
    if (done != null && done.str("path") == wp && !done.optBoolean("ok")) Note(done.str("msg"), H.RED, "circle-alert")
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Key("open here", icon = "folder-open") { Nav.repo = wp; WS.menu = null }
        Key("start here", icon = "plus") { Nav.repo = wp; WS.menu = null; WS.launch = "" }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Key(if (sure) "really remove" else "remove worktree", danger = true, icon = "trash") {
            if (!sure) sure = true
            else { Link.ask("WorktreeRemove", "WorktreeDone", JSONObject().put("repo", m.str("repo")).put("path", wp).put("force", false)); WS.menu = null }
        }
        if (done != null && !done.optBoolean("ok") && done.str("msg").contains("modified|untracked|dirty|force".toRegex())) Key("force remove", danger = true) {
            Link.ask("WorktreeRemove", "WorktreeDone", JSONObject().put("repo", m.str("repo")).put("path", wp).put("force", true)); WS.menu = null
        }
    }
}

@Composable
private fun SessionActions(s: JSONObject) {
    val name = s.str("name")
    var rename by remember { mutableStateOf(name) }
    var text by remember { mutableStateOf("") }
    var sure by remember { mutableStateOf(false) }
    val working = s.str("status") == "Working"
    val team = WS.team(name)
    T(name, H.FG, 15.sp)
    T(s.str("cwd").replace(Regex("^/home/[^/]+"), "~") + "  ·  " + H.statusWord(s.str("status")), H.FAINT, 11.sp)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Key("open", primary = true, icon = "square-terminal") { Link.attach(name); WS.saveLayout(name); WS.menu = null }
    }
    Label(if (team.size > 1) "message the team" else "message")
    Field(text, { text = it }, "type into ${if (team.size > 1) "a seat" else name}…", Modifier.fillMaxWidth(), singleLine = false, minHeight = 60.dp)
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (t in team.ifEmpty { listOf(s) }) {
            val n = t.str("name")
            Key(if (team.size > 1) n.substringAfterLast('-') else "send", primary = n == name, icon = "send", enabled = text.isNotBlank() && Link.up, why = "type a message first") {
                Link.msg("TmuxPrompt", JSONObject().put("name", n).put("text", text).put("from", Link.name())); text = ""
            }
        }
        if (team.size > 1) Key("all", icon = "users", enabled = text.isNotBlank() && Link.up) {
            for (t in team) Link.msg("TmuxPrompt", JSONObject().put("name", t.str("name")).put("text", text).put("from", Link.name())); text = ""
        }
    }
    val acct = Link.accountOf(name)
    if (acct != null) {
        val others = Link.accounts.filter { it.optBoolean("logged_in") && it.str("id") != acct.str("id") }
        Label("account: " + acct.str("label").ifEmpty { acct.str("id") } + if (acct.optBoolean("limited")) "  (hit its limit)" else "")
        if (acct.optBoolean("limited")) Note("this account hit its usage limit; switch to keep going, the conversation comes along", H.AMBER, "triangle-alert")
        if (others.isEmpty()) T("only one account logged in; add one in settings → accounts", H.FAINT, 11.sp)
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (o in others) Key("switch to " + o.str("label").ifEmpty { o.str("id") }, primary = acct.optBoolean("limited"), icon = "refresh-cw") {
                Link.msg("AccountSwitch", JSONObject().put("tmux", name).put("to", o.str("id"))); Link.say("switching $name to ${o.str("id")}…"); WS.menu = null
            }
        }
    }
    Label("rename")
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Field(rename, { rename = it }, "new name", Modifier.weight(1f))
        Key("rename", enabled = rename.isNotBlank() && rename != name, why = "type a new name first") { Link.msg("RenameTmux", JSONObject().put("name", name).put("to", WS.clean(rename))); WS.menu = null }
    }
    Key(if (sure) "really close (it's working)" else "close session", danger = true, icon = "x") {
        if (working && !sure) sure = true else { Link.msg("KillTmux", JSONObject().put("name", name)); WS.menu = null }
    }
}

/** The launcher: where (this repo, new worktree, clone), who (shell, claude, agy, team), model, first prompt. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LaunchSheet() {
    val pre = WS.launch ?: return
    var place by remember { mutableStateOf("here") } // here | worktree | clone
    var wt by remember { mutableStateOf("") }
    var url by remember { mutableStateOf("") }
    var kind by remember { mutableStateOf("Claude") }
    var model by remember { mutableIntStateOf(0) }
    var team by remember { mutableIntStateOf(0) }
    var wkind by remember { mutableStateOf("Claude") }
    var prompt by remember { mutableStateOf(pre) }
    var waiting by remember { mutableStateOf("") } // what we're waiting on before starting
    var cloneId by remember { mutableIntStateOf(-1) }
    val repo = Nav.repo.ifEmpty { "/home/herd" }
    val go = { cwd: String, base: String -> WS.start(cwd, WS.clean(base), if (kind == "shell") "" else kind, model, team, if (wkind == "shell") "" else wkind, prompt.trim()); WS.launch = null }

    // a new worktree answers with WorktreeDone{path}; a clone finishes its Exec
    val wd = Link.last["WorktreeDone"]
    LaunchedEffect(wd) {
        if (waiting == "worktree" && wd != null) {
            if (wd.optBoolean("ok")) { Nav.repo = wd.str("path"); go(wd.str("path"), wt) } else waiting = "error: " + wd.str("msg")
        }
    }
    val cloned = Link.streamDone[cloneId]
    LaunchedEffect(cloned) {
        if (waiting == "clone" && cloned != null) {
            val dir = "/home/herd/work/projects/" + url.trimEnd('/').substringAfterLast('/').removeSuffix(".git")
            if (cloned == "exit 0") { Nav.repo = dir; Link.unit("ListRepos"); go(dir, dir.substringAfterLast('/')) }
            else waiting = "error: clone failed ($cloned)\n" + Link.streams[cloneId].orEmpty().takeLast(400)
        }
    }

    ModalBottomSheet(onDismissRequest = { WS.launch = null }, containerColor = H.PANEL, scrimColor = androidx.compose.ui.graphics.Color.Black.copy(alpha = .6f)) {
        Column(Modifier.padding(horizontal = 14.dp).padding(bottom = 24.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            T("start something", H.FG, 15.sp)
            Label("where")
            Chips(listOf("here" to Nav.repoName(), "worktree" to "new worktree", "clone" to "clone a repo"), place) { place = it }
            when (place) {
                "worktree" -> Field(wt, { wt = it }, "worktree name, e.g. fix-login (branch bramble/<name>)", Modifier.fillMaxWidth())
                "clone" -> Field(url, { url = it }, "https://github.com/owner/repo  →  ~/work/projects/repo", Modifier.fillMaxWidth())
            }
            Label("who")
            Chips(listOf("shell" to "shell", "Claude" to "claude", "Agy" to "agy"), kind) { kind = it }
            if (kind == "Claude") Chips(WS.MODELS.mapIndexed { i, m -> i.toString() to m }, model.toString()) { model = it.toInt() }
            val logged = Link.accounts.filter { it.optBoolean("logged_in") }
            if (kind == "Claude" && logged.size > 1) {
                Label("account")
                Chips(logged.map { it.str("id").let { id -> (if (id == "default") "" else id) to it.str("label").ifEmpty { id } } }, WS.account) { WS.account = it }
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Label("team")
                Chips((0..4).map { it.toString() to if (it == 0) "solo" else "lead + $it" }, team.toString()) { team = it.toInt() }
            }
            if (team > 0) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Label("workers")
                Chips(listOf("Claude" to "claude", "Agy" to "agy", "shell" to "shell"), wkind) { wkind = it }
            }
            Field(prompt, { prompt = it }, if (kind == "shell" && team == 0) "nothing to type for a shell" else "first message (optional)", Modifier.fillMaxWidth(), singleLine = false, minHeight = 70.dp)
            if (waiting.startsWith("error")) Note(waiting.removePrefix("error: "), H.RED, "circle-alert")
            else if (waiting.isNotEmpty()) Note(if (waiting == "clone") "cloning…" else "making the worktree…")
            val ok = Link.up && waiting.isEmpty() && when (place) { "worktree" -> wt.isNotBlank(); "clone" -> url.contains('/'); else -> true }
            Key("start", primary = true, icon = "play", enabled = ok) {
                when (place) {
                    "worktree" -> { waiting = "worktree"; Link.ask("WorktreeAdd", "WorktreeDone", JSONObject().put("repo", repo).put("name", WS.clean(wt)).put("base", "")) }
                    "clone" -> { waiting = "clone"; cloneId = Link.exec("/home/herd/work/projects", "git clone --quiet " + shq(url.trim())) }
                    else -> go(repo, Nav.repoName())
                }
            }
        }
    }
}

fun shq(s: String) = "'" + s.replace("'", "'\\''") + "'"

@Composable
fun Chips(opts: List<Pair<String, String>>, sel: String, pick: (String) -> Unit) {
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for ((k, label) in opts) Key(label, primary = k == sel) { pick(k) }
    }
}

/** "Continue on the phone": the Mac (or another device) saved what it had open. */
@Composable
fun RestoreBanner() {
    if (!WS.restoreOn) return
    LaunchedEffect(Link.up, Link.tmuxLoaded) {
        if (Link.up && Link.tmuxLoaded && !WS.restoreAsked) { WS.restoreAsked = true; Link.msg("GetState", JSONObject().put("key", "ws.last").put("shared", true)) }
    }
    val st = Link.last["State"]
    LaunchedEffect(st) { st?.let { WS.onState(it) } }
    val (from, panes) = WS.restoreOffer ?: return
    Row(Modifier.fillMaxWidth().background(H.ACCENT.copy(alpha = .10f)).padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Ico("rotate-cw", 14.dp, H.ACCENT); Spacer(Modifier.width(8.dp))
        T("$from had ${panes.first()} open", H.FG, 11.5.sp, modifier = Modifier.weight(1f))
        Key("continue", primary = true) { Link.attach(panes.first()); WS.restoreOffer = null }
        Spacer(Modifier.width(6.dp))
        Box(Modifier.size(32.dp).clickable { WS.restoreOffer = null }, contentAlignment = Alignment.Center) { Ico("x", 14.dp) }
    }
}

/** Project tasks (package.json scripts, Makefile, cargo, justfile…) for the current workspace. */
@Composable
fun TasksPanel() {
    val root = Nav.repo
    LaunchedEffect(root, Link.up) { if (Link.up && root.isNotEmpty()) Link.ask("ProjectTasks", "ProjectTasks", JSONObject().put("root", root)) }
    val r = Link.last["ProjectTasks"]?.takeIf { it.str("root") == root }
    Panel(title = "tasks", sub = Nav.repoName()) {
        val items = r?.optJSONArray("items").objs()
        when {
            r == null -> Note(if (Link.up) "looking…" else "offline")
            items.isEmpty() -> Note("no package.json, Makefile, Cargo or justfile tasks here")
        }
        for (t in items.take(30)) Row1(t.str("label"), sub = t.str("command").take(80) + "  ·  " + t.str("source"), icon = "play") {
            Link.newTmux(WS.free("run-" + WS.clean(t.str("label"))), t.str("cwd").ifEmpty { root }, listOf("bash", "-lc", t.str("command") + "; exec bash"))
        }
    }
}
