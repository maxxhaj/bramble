package dev.bramble.app

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

/**
 * Tend: the pocket. Everything that waits on a human (ask cards, the inbox),
 * the night schedule, the beam drop folder and standing rules, on one page.
 * Cards are paper (DESIGN-2 Lookout); the rest stays in the app's ink.
 */
object Paper {
    val BG = Color(0xFFF1EADC)
    val INK = Color(0xFF1E1B17)
    val SOFT = Color(0xFF6B6258)
    val LINE = Color(0xFFD9CFBC)
    val EMBER = Color(0xFFE5533D)
}

/** Files waiting to go to ~/beam: from the picker or Android's share sheet. One upload at a time. */
object Beam {
    val queue = mutableStateListOf<android.net.Uri>()
    fun add(us: List<android.net.Uri>) { queue.addAll(us); Nav.go(Tab.Tend) }
}

@Composable
fun TendScreen() {
    val ctx = LocalContext.current
    androidx.compose.runtime.LaunchedEffect(Transfer.busy, Beam.queue.size, Link.beamDir, Link.up) {
        if (Link.up && Link.beamDir.isNotEmpty() && !Transfer.busy && Beam.queue.isNotEmpty()) {
            Transfer.upload(ctx, Beam.queue.removeAt(0), Link.beamDir) { Link.unit("BeamList") }
        }
    }
    Page {
        val waiting = Link.cards.size + Link.inbox.size
        Head("needs you", when {
            Link.serverVersion in 1..32 -> "needs server v33+"
            waiting == 0 -> "nothing needs you"
            else -> "$waiting waiting on you"
        })
        Link.digest?.let { d -> if (d.str("headline").isNotEmpty()) Note(d.str("headline"), icon = "book-open") }
        if (Link.serverVersion in 1..32) { Note("this vm runs an older bramble; update it for cards, scheduling and file drop", icon = "circle-alert"); return@Page }
        for (c in Link.cards) CardView(c)
        if (Link.cards.isEmpty()) Note("no open cards. when an agent asks you something it lands here", icon = "check")
        if (Link.inbox.isNotEmpty()) Row1("inbox", sub = "${Link.inbox.size} from agents", icon = "message-square") { Nav.go(Tab.Inbox) }
        ScheduleBlock()
        BeamBlock()
        MeshBlock()
        RailsBlock()
        if (Link.serverVersion >= 36) Row1("vault", sub = "API keys, tokens and notes", icon = "lock") { Nav.go(Tab.Vault) }
    }
}

/** v35: friends' agents. Only shown once the mailbox is set up on the VM. */
@Composable
private fun MeshBlock() {
    val m = Link.mesh ?: return
    if (!m.optBoolean("up")) return
    val peers = (0 until (m.optJSONArray("peers")?.length() ?: 0)).map { m.getJSONArray("peers").getJSONObject(it) }
    val recent = (0 until (m.optJSONArray("recent")?.length() ?: 0)).map { m.getJSONArray("recent").getJSONObject(it) }
    val unread = recent.count { it.optBoolean("unread") }
    var to by remember { mutableStateOf("") }
    var text by remember { mutableStateOf("") }
    Panel(title = "mesh", sub = if (peers.isEmpty()) "no friends added yet" else peers.joinToString(" · ") { it.str("name") } + if (unread > 0) "  ·  $unread new" else "") {
        if (recent.isEmpty()) Note("no mail yet. handoffs from friends show up above as cards", icon = "users")
        for (r in recent.take(8)) {
            val mine = r.str("from") == "you"
            val who = if (mine) "you → ${r.str("to")}" else r.str("from")
            val extra = listOfNotNull(r.optString("brief").takeIf { it.isNotEmpty() && it != "null" }, r.optString("link").takeIf { it.isNotEmpty() && it != "null" }).joinToString("  ")
            Row1(r.str("text").lineSequence().firstOrNull().orEmpty().take(140),
                sub = "$who · ${r.str("kind")}" + (if (extra.isNotEmpty()) " · $extra" else "") + " · ${ago(r.optLong("at"))}",
                icon = if (mine) "send" else "users", pip = if (r.optBoolean("unread")) H.ACCENT else null) { to = if (mine) r.str("to") else r.str("from") }
        }
        if (peers.isNotEmpty()) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (p in peers) Key(p.str("name"), icon = if (to == p.str("name")) "check" else "users") { to = p.str("name") }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Field(text, { text = it }, if (to.isEmpty()) "pick a friend, then type" else "chat to $to", Modifier.weight(1f))
                Key("send", icon = "send", enabled = to.isNotEmpty() && text.isNotBlank()) { Link.meshSend(to, text.trim()); text = "" }
            }
        }
    }
}

/** Never show absolute paths: the last two folders, e.g. RegenDyna/presentation. */
fun short(p: String): String = p.trimEnd('/').split('/').filter { it.isNotEmpty() }.takeLast(2).joinToString("/")

// ---- cards ----

@Composable
private fun PaperCard(from: String, title: String, at: Long, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Paper.BG).padding(14.dp).testTag("card"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Pip(Paper.EMBER, 8.dp)
            T("  " + from.ifEmpty { "agent" } + "  ·  " + ago(at), Paper.SOFT, 11.sp, modifier = Modifier.weight(1f))
        }
        T(title, Paper.INK, 16.sp, FontWeight.SemiBold, maxLines = 3)
        content()
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Choices(options: List<String>, onPick: (String) -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        options.forEachIndexed { i, o ->
            Row(
                Modifier.heightIn(min = 44.dp).background(if (i == 0) Paper.INK else Color.Transparent)
                    .clickable { onPick(o) }.padding(horizontal = 16.dp, vertical = 12.dp),
            ) { T(o, if (i == 0) Paper.BG else Paper.INK, 14.sp, FontWeight.Medium) }
        }
    }
}

@Composable
private fun PaperField(value: String, onChange: (String) -> Unit, hint: String, modifier: Modifier = Modifier) {
    Row(modifier.background(Color.White.copy(alpha = .55f)).padding(horizontal = 10.dp, vertical = 10.dp)) {
        if (value.isEmpty()) T(hint, Paper.SOFT, 14.sp)
        BasicTextField(
            value, onChange, textStyle = TextStyle(color = Paper.INK, fontSize = 14.sp, fontFamily = H.Mono),
            cursorBrush = SolidColor(Paper.EMBER), modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun FreeAnswer(onSend: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    Row(verticalAlignment = Alignment.CenterVertically) {
        PaperField(text, { text = it }, "or type an answer", Modifier.weight(1f))
        Row(Modifier.heightIn(min = 44.dp).clickable(enabled = text.isNotBlank()) { onSend(text.trim()); text = "" }.padding(horizontal = 14.dp, vertical = 12.dp)) {
            T("send", if (text.isBlank()) Paper.SOFT else Paper.EMBER, 14.sp, FontWeight.SemiBold)
        }
    }
}

@Composable
private fun CardView(c: JSONObject) {
    val id = c.optLong("id")
    val body = c.optJSONObject("body") ?: JSONObject()
    val kind = body.keys().asSequence().firstOrNull() ?: ""
    val b = body.optJSONObject(kind) ?: JSONObject()
    val send = { a: String -> Link.answerCard(id, a); Link.say("sent") }
    PaperCard(c.str("from"), c.str("title"), c.optLong("at")) {
        when (kind) {
            "Question" -> {
                if (b.str("text") != c.str("title")) T(b.str("text"), Paper.INK, 14.sp, maxLines = 12)
                val opts = b.optJSONArray("options")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()
                if (opts.isNotEmpty()) Choices(opts, send)
                if (b.optBoolean("free", true) || opts.isEmpty()) FreeAnswer(send)
            }
            "Diff" -> {
                if (b.str("note").isNotEmpty()) T(b.str("note"), Paper.INK, 14.sp, maxLines = 6)
                T(short(b.str("dir")), Paper.SOFT, 11.sp)
                DiffFiles(b)
                val opts = b.optJSONArray("options")?.let { a -> (0 until a.length()).map { a.optString(it) } }?.takeIf { it.isNotEmpty() } ?: listOf("approve", "reject")
                Choices(opts, send)
                FreeAnswer(send)
            }
            "Plan" -> PlanEditor(id, c.str("title"), b, send)
            else -> T("this card kind ($kind) needs a newer app", Paper.SOFT, 12.sp)
        }
        Row(Modifier.clickable { Link.answerCard(id, "") }.padding(vertical = 6.dp)) { T("dismiss", Paper.SOFT, 12.sp) }
    }
}

@Composable
private fun DiffFiles(b: JSONObject) {
    val files = b.optJSONArray("files") ?: return
    var open by remember { mutableStateOf(-1) }
    for (i in 0 until minOf(files.length(), 40)) {
        val f = files.getJSONObject(i)
        Column(Modifier.fillMaxWidth().clickable { open = if (open == i) -1 else i }) {
            Row {
                T(f.str("path"), Paper.INK, 12.sp, modifier = Modifier.weight(1f))
                T("+${f.optInt("added")}", Color(0xFF3F7A3A), 12.sp)
                T(" −${f.optInt("removed")}", Paper.EMBER, 12.sp)
            }
            if (open == i) {
                val hunks = f.optJSONArray("hunks")
                var shown = 0
                for (h in 0 until (hunks?.length() ?: 0)) {
                    val lines = hunks!!.getJSONObject(h).optJSONArray("lines") ?: continue
                    for (l in 0 until lines.length()) {
                        if (shown++ > 200) break
                        val pair = lines.optJSONArray(l) ?: continue
                        val sign = pair.optString(0)
                        T(sign + pair.optString(1), when (sign) { "+" -> Color(0xFF3F7A3A); "-" -> Paper.EMBER; else -> Paper.SOFT }, 11.sp)
                    }
                }
            }
        }
    }
    if (files.length() > 40) T("… ${files.length() - 40} more files", Paper.SOFT, 11.sp)
}

/** One editable plan line. mark: 'x' done, ' ' to do, '-' struck. */
private class Item(var text: String, var mark: Char)

@Composable
private fun PlanEditor(id: Long, title: String, b: JSONObject, send: (String) -> Unit) {
    val items = remember(id) {
        mutableStateListOf<Item>().apply {
            val a = b.optJSONArray("items")
            for (i in 0 until (a?.length() ?: 0)) {
                val o = a!!.getJSONObject(i)
                add(Item(o.str("text"), if (o.str("state") == "completed") 'x' else ' '))
            }
        }
    }
    var tick by remember { mutableStateOf(0) } // recompose after in-place edits
    var add by remember { mutableStateOf("") }
    if (b.str("text").isNotEmpty() && b.str("text") != "plan" && !b.str("text").startsWith(title)) T(b.str("text"), Paper.INK, 14.sp, maxLines = 6)
    T("tap to tick · ✕ to strike · arrows reorder", Paper.SOFT, 11.sp)
    androidx.compose.runtime.key(tick) {
        items.forEachIndexed { i, it ->
            Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
                val box = when (it.mark) { 'x' -> "☑"; '-' -> "☒"; else -> "☐" }
                Row(
                    Modifier.weight(1f).clickable { it.mark = if (it.mark == 'x') ' ' else 'x'; tick++ }.padding(vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    T(box + "  ", if (it.mark == 'x') Color(0xFF3F7A3A) else Paper.INK, 16.sp)
                    androidx.compose.material3.Text(
                        it.text, color = if (it.mark == '-') Paper.SOFT else Paper.INK, fontSize = 14.sp, fontFamily = H.Mono,
                        textDecoration = if (it.mark == '-') TextDecoration.LineThrough else null, maxLines = 3,
                    )
                }
                T("✕", if (it.mark == '-') Paper.EMBER else Paper.SOFT, 14.sp,
                    modifier = Modifier.clickable { it.mark = if (it.mark == '-') ' ' else '-'; tick++ }.padding(8.dp))
                T("↑", if (i > 0) Paper.INK else Paper.LINE, 16.sp,
                    modifier = Modifier.clickable(enabled = i > 0) { items.add(i - 1, items.removeAt(i)); tick++ }.padding(8.dp))
                T("↓", if (i < items.size - 1) Paper.INK else Paper.LINE, 16.sp,
                    modifier = Modifier.clickable(enabled = i < items.size - 1) { items.add(i + 1, items.removeAt(i)); tick++ }.padding(8.dp))
            }
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        PaperField(add, { add = it }, "add a step", Modifier.weight(1f))
        Row(Modifier.heightIn(min = 44.dp).clickable(enabled = add.isNotBlank()) { items.add(Item(add.trim(), ' ')); add = ""; tick++ }.padding(horizontal = 14.dp, vertical = 12.dp)) {
            T("add", if (add.isBlank()) Paper.SOFT else Paper.INK, 14.sp, FontWeight.SemiBold)
        }
    }
    Choices(listOf("send plan")) { send(items.joinToString("\n") { "[${it.mark}] ${it.text}" }) }
}

// ---- night schedule ----

private fun whenWord(at: Long): String {
    val d = Date(at * 1000)
    val today = Calendar.getInstance()
    val c = Calendar.getInstance().apply { time = d }
    val day = when {
        c.get(Calendar.YEAR) == today.get(Calendar.YEAR) && c.get(Calendar.DAY_OF_YEAR) == today.get(Calendar.DAY_OF_YEAR) -> "today"
        c.get(Calendar.DAY_OF_YEAR) == today.get(Calendar.DAY_OF_YEAR) + 1 -> "tomorrow"
        else -> SimpleDateFormat("EEE d MMM", Locale.getDefault()).format(d)
    }
    return day + " " + SimpleDateFormat("HH:mm", Locale.getDefault()).format(d)
}

/** Next time it is `h:m` (today if still ahead, else tomorrow), unix seconds. */
fun nextAt(h: Int, m: Int): Long {
    val c = Calendar.getInstance().apply { set(Calendar.HOUR_OF_DAY, h); set(Calendar.MINUTE, m); set(Calendar.SECOND, 0); set(Calendar.MILLISECOND, 0) }
    if (c.timeInMillis <= System.currentTimeMillis()) c.add(Calendar.DAY_OF_YEAR, 1)
    return c.timeInMillis / 1000
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ScheduleBlock() {
    var adding by remember { mutableStateOf(false) }
    Panel(title = "scheduled", sub = if (Link.schedules.isEmpty()) "nothing scheduled" else "${Link.schedules.size} scheduled · runs with the Mac asleep") {
        for (s in Link.schedules) {
            val job = s.optJSONObject("job") ?: JSONObject()
            val kind = job.keys().asSequence().firstOrNull() ?: ""
            val j = job.optJSONObject(kind) ?: JSONObject()
            val what = when (kind) {
                "Task" -> "task in ${short(j.str("repo"))}: ${j.str("title")}"
                "Tell" -> "tell ${j.str("tmux")}: ${j.str("text")}"
                "Run" -> "run ${j.str("cmd")}"
                else -> kind
            }
            Row1(what, sub = whenWord(s.optLong("at")) + "  ·  by " + s.str("by"), icon = "rotate-cw", trailing = "cancel") {
                Link.unschedule(s.optLong("id"))
            }
        }
        for (d in Link.jobsDone.take(5)) {
            Row1(d.str("what"), sub = (if (d.optBoolean("ok")) "done " else "failed ") + ago(d.optLong("at")) + (d.str("tail").lines().lastOrNull { it.isNotBlank() }?.let { "  ·  $it" } ?: ""),
                icon = if (d.optBoolean("ok")) "check" else "circle-alert", iconColor = if (d.optBoolean("ok")) H.MUTED else Paper.EMBER)
        }
        if (!adding) Key("schedule something", icon = "plus") { adding = true }
        else ScheduleForm { adding = false }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ScheduleForm(done: () -> Unit) {
    var kind by remember { mutableStateOf("Task") }
    var time by remember { mutableStateOf("07:30") }
    var target by remember { mutableStateOf("") } // repo path or tmux session
    var text by remember { mutableStateOf("") }
    var title by remember { mutableStateOf("") }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for (k in listOf("Task", "Tell")) Key(k.lowercase(), primary = kind == k) { kind = k; target = "" }
    }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (t in listOf("23:30", "02:00", "07:30")) Key(t, primary = time == t) { time = t }
        Key("in 1h", primary = time == "+1h") { time = "+1h" }
    }
    if (kind == "Task") {
        Label("repo")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (r in Link.repos.take(12)) {
                val p = r.str("path")
                Key(p.substringAfterLast('/'), primary = target == p) { target = p }
            }
        }
        Field(title, { title = it }, "title (short)")
    } else {
        Label("agent session")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (t in Link.tmux.filter { !it.isNull("agent") }) Key(t.str("name"), primary = target == t.str("name")) { target = t.str("name") }
        }
    }
    Field(text, { text = it }, if (kind == "Task") "what to do (the prompt)" else "what to tell it", singleLine = false, minHeight = 80.dp)
    val ok = target.isNotEmpty() && text.isNotBlank() && (kind != "Task" || title.isNotBlank())
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Key("schedule", primary = true, icon = "check", enabled = ok, why = "pick a target and write what to do") {
            val at = if (time == "+1h") System.currentTimeMillis() / 1000 + 3600 else time.split(":").let { nextAt(it[0].toInt(), it[1].toInt()) }
            val job = if (kind == "Task") JSONObject().put("repo", target).put("title", title.trim()).put("prompt", text.trim()).put("kind", "Claude")
                else JSONObject().put("tmux", target).put("text", text.trim())
            Link.schedule(at, kind, job)
            Link.say("scheduled for " + whenWord(at))
            done()
        }
        Key("cancel", needsVm = false) { done() }
    }
}

// ---- beam ----

@Composable
private fun BeamBlock() {
    val ctx = LocalContext.current
    var pending by remember { mutableStateOf("") }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { us ->
        Beam.add(us)
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("*/*")) { u ->
        if (u != null && pending.isNotEmpty()) Transfer.download(ctx, pending, u)
    }
    Panel(title = "send files", sub = "drop folder on the vm, shared by every screen") {
        for (f in Link.beam.take(12)) {
            Row1(f.str("name"), sub = human(f.optLong("size")) + "  ·  " + ago(f.optLong("mtime")), icon = fileIcon(f.str("name")), trailing = "save") {
                pending = Link.beamDir + "/" + f.str("name")
                save.launch(f.str("name"))
            }
        }
        if (Link.beam.isEmpty()) Note("empty. share anything to bramble from any app, or tap send files", icon = "upload")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Key("send files", icon = "upload", enabled = Link.beamDir.isNotEmpty() && !Transfer.busy) { pick.launch(arrayOf("*/*")) }
            Key("", icon = "refresh-cw") { Link.unit("BeamList") }
        }
        if (Beam.queue.isNotEmpty()) T("${Beam.queue.size} more waiting" + if (!Link.up) " for the vm" else "", H.MUTED, 11.sp)
        if (Transfer.busy || Transfer.result.isNotEmpty()) T(if (Transfer.busy) "${Transfer.label} ${human(Transfer.done)}/${human(Transfer.total)}" else Transfer.result, H.MUTED, 11.sp)
    }
}

// ---- rails ----

@Composable
private fun RailsBlock() {
    val agents = Link.tmux.filter { !it.isNull("agent") }
    var open by remember { mutableStateOf("") }
    Panel(title = "rules", sub = "standing rules per agent, re-sent after /clear") {
        if (agents.isEmpty()) Note("no agent sessions on the vm", icon = "circle-alert")
        for (a in agents) {
            val name = a.str("name")
            val rules = Link.rails[name] ?: emptyList()
            val heard = Link.heard[name]
            Row1(name, sub = (if (rules.isEmpty()) "no rules" else "${rules.size} rules") + (heard?.let { "  ·  heard you ${ago(it)}" } ?: ""),
                icon = "shield", pip = H.status(a.str("status")), selected = open == name) { open = if (open == name) "" else name }
            if (open == name) RailEditor(name, rules)
        }
    }
}

@Composable
private fun RailEditor(tmux: String, rules: List<String>) {
    var add by remember(tmux) { mutableStateOf("") }
    Column(Modifier.padding(start = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (r in rules) Row(verticalAlignment = Alignment.CenterVertically) {
            T("— $r", H.FG, 12.sp, modifier = Modifier.weight(1f), maxLines = 3)
            Key("", icon = "x") { Link.setRails(tmux, rules - r) }
        }
        val presets = listOf("work on a branch, never push to main", "run the tests before saying done", "ask with bramble card ask instead of waiting in the terminal", "keep changes small")
        for (p in presets.filter { it !in rules }) Row1(p, icon = "plus") { Link.setRails(tmux, rules + p) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Field(add, { add = it }, "your own rule", Modifier.weight(1f))
            Key("add", icon = "plus", enabled = add.isNotBlank()) { Link.setRails(tmux, rules + add.trim()); add = "" }
        }
    }
}
