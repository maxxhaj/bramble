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
    Home("Home", "layout-grid"),
    Tend("Needs you", "check"),
    Live("Agents", "users"),
    Inbox("Inbox", "message-square"),
    Control("Rules", "zap"),
    Files("Files", "folder"),
    Git("Tasks", "git-branch"),
    Preview("Preview", "globe"),
    Client("Requests", "braces"),
    Procs("Processes", "cpu"),
    Services("Services", "server-cog"),
    Logs("Logs", "scroll-text"),
    Prs("PRs", "git-pull-request"),
    Search("Search", "search"),
    Pair("Pair", "qr-code"),
    Vault("Vault", "lock"),
    Settings("Settings", "settings"),
}

/** What the bottom bar shows on a phone; the rest live under "more". */
val PHONE_TABS = listOf(Tab.Home, Tab.Tend, Tab.Live, Tab.Files)

/** App-wide navigation, so any screen can open a terminal, a page or a file. */
object Nav {
    var tab by mutableStateOf(Tab.Home)
    /** Workspace (repo path) the screens act in; "" = home dir. */
    var repo by mutableStateOf("")
    var web by mutableStateOf<Pair<String, String>?>(null) // title, url
    var file by mutableStateOf<String?>(null)
    /** Procs sort, set by the home gauges: "cpu" or "mem". */
    var procSort by mutableStateOf("cpu")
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
        if (intent?.hasExtra("inbox") == true) Nav.tab = Tab.Inbox
        intent?.let { shared(it) }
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
        if (i.hasExtra("inbox")) Nav.tab = Tab.Inbox
        shared(i)
    }

    /** Share sheet → bramble: queue the files for ~/beam on the VM. */
    @Suppress("DEPRECATION")
    private fun shared(i: Intent) {
        val us = when (i.action) {
            Intent.ACTION_SEND -> listOfNotNull(i.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))
            Intent.ACTION_SEND_MULTIPLE -> i.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
            else -> return
        }
        if (us.isNotEmpty()) Beam.add(us)
        else i.getStringExtra(Intent.EXTRA_TEXT)?.let { Link.say("only files can be beamed for now") }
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
        Box(Modifier.fillMaxSize()) {
            when {
                Link.server.isEmpty() || (Link.notPaired && !Link.up) -> PairScreen(this@MainActivity)
                Link.openSession != null -> TermScreen()
                Nav.web != null -> WebScreen(Nav.web!!.first, Nav.web!!.second) { Nav.web = null }
                Nav.file != null -> FileView(Nav.file!!) { Nav.file = null }
                Link.openRun != null -> RunScreen()
                else -> Shell()
            }
            // above every screen, clear of the bottom bar / key row
            Toast(Modifier.align(Alignment.BottomCenter).padding(bottom = 76.dp))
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
            ModalNavigationDrawer(drawerState = drawer, gesturesEnabled = drawer.isOpen, scrimColor = Color.Black.copy(alpha = .6f), drawerContent = {
                Column(Modifier.fillMaxHeight().width(300.dp).background(H.PANEL).border(1.dp, H.LINE)) {
                    WorkspaceTree { scope.launch { drawer.close() } }
                }
            }) {
                Column(Modifier.fillMaxSize()) {
                    TopBar(menu = { scope.launch { drawer.open() } })
                    RestoreBanner()
                    Box(Modifier.weight(1f).fillMaxWidth()) { Content(compact = true) }
                    BottomBar(onMore = { more = true })
                }
            }
            if (more) MoreSheet { more = false }
        } else {
            // medium: rail; expanded: rail + workspace list + pane
            Row(Modifier.fillMaxSize()) {
                if (w >= 840.dp) Column(Modifier.fillMaxHeight().width(300.dp).background(H.PANEL).border(1.dp, H.LINE)) { WorkspaceTree {} }
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    TopBar(menu = null)
                    RestoreBanner()
                    Box(Modifier.weight(1f).fillMaxWidth()) { Content(compact = false) }
                }
                Rail()
            }
        }
        ActionSheet()
        LaunchSheet()
    }
}

/** Short-lived line at the bottom: what a tap did, or why it failed. Tap to dismiss. */
@Composable
fun Toast(modifier: Modifier = Modifier) {
    val t = Link.toast
    if (t.isEmpty()) return
    LaunchedEffect(Link.toastAt) { kotlinx.coroutines.delay(if (Link.toastBad) 6000 else 2500); Link.toast = "" }
    Row(
        modifier.padding(horizontal = 16.dp).widthIn(max = 520.dp).background(H.PANEL_HI).border(1.dp, if (Link.toastBad) H.RED else H.LINE)
            .clickable { Link.toast = "" }.padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Ico(if (Link.toastBad) "circle-alert" else "check", 14.dp, if (Link.toastBad) H.RED else H.GREEN)
        Spacer(Modifier.width(8.dp))
        T(t, H.FG, 12.sp, maxLines = 3)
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
                Link.up -> (if (wide) m?.str("host")?.ifEmpty { null } ?: "online" else "") +
                    (if (Link.pathAddr.isNotEmpty()) "  " + (if (Link.direct) "direct" else "relay") else "") +
                    if (Link.rtt >= 0) "  ${Link.rtt}ms" else ""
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
        NavItem("More", "ellipsis", Nav.tab !in PHONE_TABS, Modifier.weight(1f), onMore)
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
            Label("More", Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
            for (t in Tab.entries.filter { it !in PHONE_TABS })
                Row1(t.label, icon = t.icon, selected = Nav.tab == t) { Nav.go(t); close() }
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
            onLong = { WS.menu = s },
        ) { Link.attach(s.str("name")); WS.saveLayout(s.str("name")); after() }
    }
}

@Composable
// no cross-fade: during a fade both tabs are composed and the old one can still take a tap
fun Content(compact: Boolean) = Nav.tab.let { tab ->
    when (tab) {
        Tab.Home -> HomeScreen(compact)
        Tab.Live -> LiveScreen()
        Tab.Inbox -> InboxScreen()
        Tab.Tend -> TendScreen()
        Tab.Control -> ControlScreen()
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
        Tab.Vault -> VaultScreen()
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
fun Offline() = Note((if (Link.bye.isNotEmpty()) "server restarting, back in a moment" else "offline, reconnecting…") + "  ·  app " + BuildConfig.VERSION_NAME + (if (Link.connErr.isNotEmpty()) "\n" + Link.connErr.take(160) else ""), H.AMBER, "wifi-off")
