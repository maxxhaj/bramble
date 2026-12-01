package dev.bramble.app

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/** Screens, in the Mac rail's order (view.rs View + the rail extras). */
enum class Tab(val label: String, val icon: String) {
    Home("home", "layout-grid"),
    Live("live", "users"),
    Files("files", "folder"),
    Git("git", "git-branch"),
    Preview("preview", "globe"),
    Client("client", "braces"),
    Procs("procs", "cpu"),
    Services("services", "server-cog"),
    Logs("logs", "scroll-text"),
    Prs("PRs", "git-pull-request"),
    Search("search", "search"),
    Pair("pair", "qr-code"),
    Settings("settings", "settings"),
}

/** What the bottom bar shows on a phone; the rest live under "more". */
val PHONE_TABS = listOf(Tab.Home, Tab.Live, Tab.Files, Tab.Git)

/** App-wide navigation, so any screen can open a terminal, a page or a file. */
object Nav {
    var tab by mutableStateOf(Tab.Home)
    /** Workspace (repo path) the screens act in; "" = home dir. */
    var repo by mutableStateOf("")
    var web by mutableStateOf<Pair<String, String>?>(null) // title, url
    var file by mutableStateOf<String?>(null)
    val back = ArrayDeque<Tab>()
    fun go(t: Tab) { if (t != tab) { back.addLast(tab); if (back.size > 20) back.removeFirst() }; tab = t }
    fun repoName(): String = Link.repos.firstOrNull { it.str("path") == repo }?.str("name") ?: repo.substringAfterLast('/').ifEmpty { "~" }
}

class MainActivity : ComponentActivity() {
    private var pairLink by mutableStateOf<Uri?>(null)

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        enableEdgeToEdge()
        pairLink = intent?.data
        Link.resume(this)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(background = H.BG, surface = H.PANEL, primary = H.ACCENT, onSurface = H.FG)) {
                Box(Modifier.fillMaxSize().background(H.BG).safeDrawingPadding()) { App() }
            }
        }
    }

    override fun onNewIntent(i: Intent) {
        super.onNewIntent(i)
        i.data?.let { pairLink = it }
    }

    @Composable
    private fun App() {
        LaunchedEffect(pairLink) {
            val u = pairLink ?: return@LaunchedEffect
            val s = u.getQueryParameter("server"); val t = u.getQueryParameter("token")
            if (!s.isNullOrBlank() && !t.isNullOrBlank()) Link.connect(this@MainActivity, s, t)
            pairLink = null
        }
        // first workspace once repos arrive
        LaunchedEffect(Link.repos) {
            if (Nav.repo.isEmpty() || Link.repos.none { it.str("path") == Nav.repo })
                Nav.repo = Link.repos.firstOrNull()?.str("path") ?: ""
        }
        when {
            Link.server.isEmpty() || (Link.notPaired && !Link.up) -> PairScreen(this)
            Link.openSession != null -> TermScreen()
            Nav.web != null -> WebScreen(Nav.web!!.first, Nav.web!!.second) { Nav.web = null }
            Nav.file != null -> FileView(Nav.file!!) { Nav.file = null }
            Link.openRun != null -> RunScreen()
            else -> Shell()
        }
    }
}

/** Everything but the full-screen views: bars, rail, workspaces, the current tab. */
@Composable
fun Shell(startMore: Boolean = false) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val w = maxWidth
        val drawer = rememberDrawerState(DrawerValue.Closed)
        val scope = rememberCoroutineScope()
        var more by remember { mutableStateOf(startMore) }
        BackHandler(enabled = Nav.back.isNotEmpty() || drawer.isOpen) {
            if (drawer.isOpen) scope.launch { drawer.close() } else Nav.tab = Nav.back.removeLast()
        }
        if (w < 600.dp) {
            // compact: top bar, content, bottom bar; workspaces in a drawer
            ModalNavigationDrawer(drawerState = drawer, scrimColor = Color.Black.copy(alpha = .6f), drawerContent = {
                Column(Modifier.fillMaxHeight().width(300.dp).background(H.PANEL).border(1.dp, H.LINE)) {
                    Workspaces { scope.launch { drawer.close() } }
                }
            }) {
                Column(Modifier.fillMaxSize()) {
                    TopBar(menu = { scope.launch { drawer.open() } })
                    Box(Modifier.weight(1f).fillMaxWidth()) { Content(compact = true) }
                    BottomBar(onMore = { more = true })
                }
            }
            if (more) MoreSheet { more = false }
        } else {
            // medium: rail; expanded: rail + workspace list + pane
            Row(Modifier.fillMaxSize()) {
                if (w >= 840.dp) Column(Modifier.fillMaxHeight().width(300.dp).background(H.PANEL).border(1.dp, H.LINE)) { Workspaces {} }
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    TopBar(menu = null)
                    Box(Modifier.weight(1f).fillMaxWidth()) { Content(compact = false) }
                }
                Rail()
            }
        }
    }
}

@Composable
private fun TopBar(menu: (() -> Unit)?) {
    val m = Link.machine
    val wide = menu == null
    Row(
        Modifier.fillMaxWidth().height(48.dp).background(H.BG).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (menu != null) Box(Modifier.size(44.dp).clickable(onClick = menu), contentAlignment = Alignment.Center) { Ico("panel-left", 18.dp) }
        else Spacer(Modifier.width(8.dp))
        T("bramble", H.FG, 14.sp, androidx.compose.ui.text.font.FontWeight.SemiBold)
        T("  /  ${Nav.tab.label}", H.FAINT, 13.sp, modifier = Modifier.weight(1f))
        if (wide && m != null && Link.up) T("cpu ${(m.optDouble("cpu") * 100).toInt()}%  ram ${(m.optDouble("mem_used") * 100 / m.optDouble("mem_total").coerceAtLeast(1.0)).toInt()}%", H.FAINT, 11.sp, modifier = Modifier.padding(end = 10.dp))
        Pip(when { Link.bye.isNotEmpty() -> H.AMBER; Link.up -> H.GREEN; Link.connecting -> H.AMBER; else -> H.RED })
        T(
            " " + when {
                Link.bye.isNotEmpty() -> "restarting"
                Link.up -> if (wide) m?.str("host")?.ifEmpty { null } ?: "online" else ""
                Link.connecting -> "connecting"
                else -> "offline"
            },
            H.MUTED, 11.sp, modifier = Modifier.padding(end = 8.dp),
        )
    }
    Divider()
    if (!Link.up && !Link.connecting) Row(Modifier.fillMaxWidth().background(H.AMBER.copy(alpha = .12f)).padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Ico("wifi-off", 13.dp, H.AMBER); Spacer(Modifier.width(8.dp))
        T(if (Link.bye.isNotEmpty()) "server restarting, back in a moment" else ago(Link.lastSeen).let { if (it.isEmpty() || it == "now") "offline, reconnecting…" else "offline for $it, reconnecting…" }, H.AMBER, 11.sp, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun BottomBar(onMore: () -> Unit) {
    Divider()
    Row(Modifier.fillMaxWidth().height(60.dp).background(H.BG)) {
        for (t in PHONE_TABS) NavItem(t.label, t.icon, Nav.tab == t, Modifier.weight(1f)) { Nav.go(t) }
        NavItem("more", "ellipsis", Nav.tab !in PHONE_TABS, Modifier.weight(1f), onMore)
    }
}

@Composable
private fun Rail() {
    Column(
        Modifier.fillMaxHeight().width(62.dp).background(H.BG).border(1.dp, H.LINE).verticalScroll(rememberScrollState()),
    ) { for (t in Tab.entries) NavItem(t.label, t.icon, Nav.tab == t, Modifier.fillMaxWidth().height(62.dp)) { Nav.go(t) } }
}

@Composable
private fun NavItem(label: String, icon: String, on: Boolean, modifier: Modifier, onClick: () -> Unit) {
    Box(modifier.clickable(onClick = onClick)) {
        if (on) Box(Modifier.fillMaxHeight().width(2.dp).background(H.ACCENT).align(Alignment.CenterStart))
        Column(Modifier.fillMaxSize().background(if (on) H.ACCENT.copy(alpha = .08f) else Color.Transparent),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            Ico(icon, 20.dp, if (on) H.ACCENT else H.MUTED)
            Spacer(Modifier.height(3.dp))
            T(label, if (on) H.FG else H.FAINT, 10.sp)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MoreSheet(close: () -> Unit) {
    ModalBottomSheet(onDismissRequest = close, containerColor = H.PANEL, scrimColor = Color.Black.copy(alpha = .6f),
        dragHandle = { Box(Modifier.padding(10.dp).size(36.dp, 3.dp).background(H.LINE)) }) {
        Column(Modifier.padding(bottom = 24.dp)) {
            Label("more", Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
            for (t in Tab.entries.filter { it !in PHONE_TABS })
                Row1(t.label, icon = t.icon, selected = Nav.tab == t) { Nav.go(t); close() }
        }
    }
}

/** Repos (workspaces) with their tmux sessions under them. */
@Composable
private fun Workspaces(done: () -> Unit) {
    var filter by remember { mutableStateOf("") }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Field(filter, { filter = it }, "filter", Modifier.weight(1f))
            Box(Modifier.size(40.dp).clickable { Nav.go(Tab.Live); done() }, contentAlignment = Alignment.Center) { Ico("plus", 16.dp) }
        }
        Divider()
        val repos = Link.repos.filter { filter.isBlank() || it.str("name").contains(filter, true) }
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
                for (s in Link.tmux.filter { it.str("cwd").startsWith(path) })
                    SessionRow(s, indent = true) { done() }
            }
        }
    }
}

/** One tmux session: status pip, agent icon, name, what it runs. */
@Composable
fun SessionRow(s: org.json.JSONObject, indent: Boolean = false, after: () -> Unit = {}) {
    val st = s.str("status")
    val agent = s.str("agent")
    Box(Modifier.padding(start = if (indent) 18.dp else 0.dp)) {
        Row1(
            s.str("name"),
            sub = listOf(H.statusWord(st), s.str("command"), if (s.optInt("attached") > 0) "${s.optInt("attached")} attached" else "")
                .filter { it.isNotEmpty() }.joinToString("  ·  "),
            icon = when (agent) { "Claude" -> "bot"; "Agy" -> "sparkles"; else -> "square-terminal" },
            pip = H.status(st),
            trailing = ago(s.optLong("created")),
        ) { Link.attach(s.str("name")); after() }
    }
}

@Composable
fun Content(compact: Boolean) {
    when (Nav.tab) {
        Tab.Home -> HomeScreen(compact)
        Tab.Live -> LiveScreen()
        Tab.Files -> FilesScreen()
        Tab.Git -> GitScreen()
        Tab.Preview -> PreviewScreen()
        Tab.Client -> ClientScreen()
        Tab.Procs -> ProcsScreen()
        Tab.Services -> ServicesScreen()
        Tab.Logs -> LogsScreen()
        Tab.Prs -> PrsScreen()
        Tab.Search -> SearchScreen()
        Tab.Pair -> PairInfoScreen()
        Tab.Settings -> SettingsScreen()
    }
}

/** Scrollable screen body with the Mac's 12dp gutters. */
@Composable
fun Page(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp), content = content)
}

/** Header strip for a screen: title + right-side actions. */
@Composable
fun Head(title: String, sub: String = "", actions: @Composable RowScope.() -> Unit = {}) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            T(title, H.FG, 15.sp)
            if (sub.isNotEmpty()) T(sub, H.FAINT, 11.sp)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), content = actions)
    }
    Divider()
}

@Composable
fun Offline() = Note(if (Link.bye.isNotEmpty()) "server restarting, back in a moment" else "offline, reconnecting…", H.AMBER, "wifi-off")
