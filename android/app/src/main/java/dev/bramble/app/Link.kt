package dev.bramble.app

import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject

fun JSONArray?.objs(): List<JSONObject> =
    if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }

fun JSONObject.str(k: String): String = if (isNull(k)) "" else optString(k)

/**
 * App-wide state, fed by one thread that polls bramble-core. Server lists are
 * kept as the JSON the server sent (bramble-proto field names), so a screen
 * reads exactly what the Mac client reads.
 */
object Link {
    private val main = Handler(Looper.getMainLooper())
    private var started = false

    var server by mutableStateOf("")
    /** Run screen: answer plain Allow questions for me (saved in prefs "bramble"). */
    var autoAllow by mutableStateOf(false)
    var up by mutableStateOf(false)
    var connecting by mutableStateOf(false)
    var connErr by mutableStateOf("")
    var notPaired by mutableStateOf(false)
    private var _lastError = mutableStateOf("")
    /** Anything that failed. Shown as a red toast, kept in Settings > connection. */
    var lastError: String
        get() = _lastError.value
        set(v) { _lastError.value = v; if (v.isNotEmpty()) say(v, bad = true) }
    var serverVersion by mutableIntStateOf(0)
    /** Application context once connect/resume ran (push, receivers). */
    var appCtx: Context? = null
    /** v28 inbox, newest first (server pushes the whole list on change). */
    var inbox by mutableStateOf<List<JSONObject>>(emptyList())
    // ---- v33 swiss knife ----
    /** Open ask cards (question / diff / plan), oldest first. */
    var cards by mutableStateOf<List<JSONObject>>(emptyList())
    /** Standing rules per tmux session: name -> rules. */
    var rails by mutableStateOf<Map<String, List<String>>>(emptyMap())
    /** Scheduled jobs, soonest first. */
    var schedules by mutableStateOf<List<JSONObject>>(emptyList())
    /** v34: finished scheduled jobs (newest first) and the morning digest. */
    var jobsDone by mutableStateOf<List<JSONObject>>(emptyList())
    var digest by mutableStateOf<JSONObject?>(null)
    /** v35 Pip Mesh: {up, peers:[{name,ip}], recent:[MeshMsg]}. Peer text is untrusted: show only. */
    var mesh by mutableStateOf<JSONObject?>(null)
    /** v36 vault: modules with key names only. Values live in [vaultValues] while the vault screen is open, never on disk. */
    var vault by mutableStateOf<List<JSONObject>>(emptyList())
    val vaultValues = androidx.compose.runtime.mutableStateMapOf<String, String>()
    fun vaultGet(m: String, k: String) = msg("VaultGet", JSONObject().put("module", m).put("key", k))
    fun vaultSet(m: String, k: String, v: String) = msg("VaultSet", JSONObject().put("module", m).put("key", k).put("value", v))
    fun vaultDelete(m: String, k: String) = msg("VaultDelete", JSONObject().put("module", m).put("key", k))
    fun meshSend(peer: String, text: String, kind: String = "chat", context: String = "general") =
        msg("MeshSend", JSONObject().put("peer", peer).put("text", text).put("kind", kind).put("context", context).put("task", ""))
    var beamDir by mutableStateOf("")
    var beam by mutableStateOf<List<JSONObject>>(emptyList())
    /** tmux -> unix seconds the agent last picked up a prompt. */
    var heard by mutableStateOf<Map<String, Long>>(emptyMap())
    /** task id -> {prompt, lead_run, lead_status}. */
    var taskExtras by mutableStateOf<Map<Int, JSONObject>>(emptyMap())
    var exts by mutableStateOf<List<JSONObject>>(emptyList())

    fun answerCard(id: Long, answer: String) {
        msg("CardAnswer", JSONObject().put("id", id).put("answer", answer))
        cards = cards.filter { it.optLong("id") != id }
    }
    fun setRails(tmux: String, rules: List<String>) =
        msg("SetRails", JSONObject().put("tmux", tmux).put("rules", JSONArray(rules)))
    fun schedule(at: Long, kind: String, job: JSONObject) =
        msg("Schedule", JSONObject().put("at", at).put("job", JSONObject().put(kind, job)))
    fun unschedule(id: Long) = msg("Unschedule", JSONObject().put("id", id))
    /** Open a VM loopback page (port + url) through a forwarded local port. */
    fun showWeb(title: String, port: Int, url: String) {
        kotlin.concurrent.thread {
            val lp = forward(port)
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                if (lp > 0) Nav.web = title to url.replace("127.0.0.1:$port", "127.0.0.1:$lp").replace("localhost:$port", "127.0.0.1:$lp")
                else if (!test) lastError = "couldn't reach port $port on the VM"
            }
        }
    }
    private val onUp = mutableListOf<() -> Unit>()

    /** Run `f` once the link is up (now, or after the next Welcome). */
    fun whenUp(ctx: Context, f: () -> Unit) {
        if (up && serverVersion > 0) { f(); return }
        onUp.add(f)
        if (!connecting) resume(ctx)
    }

    // pushed by the server on connect and on change
    var machine by mutableStateOf<JSONObject?>(null)
    var tmux by mutableStateOf<List<JSONObject>>(emptyList())
    var tmuxLoaded by mutableStateOf(false)
    var repos by mutableStateOf<List<JSONObject>>(emptyList())
    var ports by mutableStateOf<List<JSONObject>>(emptyList())
    var procs by mutableStateOf<List<JSONObject>>(emptyList())
    var units by mutableStateOf<List<JSONObject>>(emptyList())
    var net by mutableStateOf<JSONObject?>(null)
    val notes = mutableStateListOf<JSONObject>()
    var health by mutableStateOf<JSONObject?>(null)
    /** epoch s of the last Machine sample, for the offline strip */
    var lastSeen by mutableStateOf(0L)
    /** "restarting" while the server said Bye and we haven't reconnected yet. */
    var bye by mutableStateOf("")
    var runs by mutableStateOf<List<JSONObject>>(emptyList())
    /** Transcript of the open agent run (Block JSON, index = position). */
    val blocks = mutableStateListOf<JSONObject>()
    var openRun by mutableStateOf<Int?>(null)

    /** Newest reply per kind for request/reply screens (Dir, File, Git, Prs, ...). */
    val last = mutableStateMapOf<String, JSONObject>()
    /** Code that wants every reply of a kind, not just the latest (chunked transfers). */
    val hooks = HashMap<String, (JSONObject) -> Unit>()

    // Exec / Tail output keyed by id
    val streams = mutableStateMapOf<Int, String>()
    val streamDone = mutableStateMapOf<Int, String>()

    var artifactsBase by mutableStateOf("")
    var artifacts by mutableStateOf<List<JSONObject>>(emptyList())
    var artifactsState by mutableStateOf("idle") // idle | loading | done

    /** Set when we asked to attach/create; the next Spawned opens it. */
    var wantOpen: String? = null
    var openSession by mutableStateOf<Int?>(null)
    var openTitle by mutableStateOf("")
    /** The phone joins as a viewer that doesn't shrink the window (v23) unless told to take the size. */
    // default: the phone sets the size. View-only keeps the Mac's width (190+ columns), which is unreadable in portrait
    var viewOnly by mutableStateOf(false)

    val term = Term()
    /** Local scrollback (plain lines from tmux, oldest first), so scrolling never waits on the network. */
    @Volatile var hist: List<String> = emptyList()
    var histAt = 0L
    /** Lines the terminal view is scrolled up locally (shown in the header). */
    var histUp by mutableIntStateOf(0)
    fun fetchHistory() {
        val n = openTitle.ifEmpty { return }
        histAt = System.currentTimeMillis() // one request in flight at a time
        msg("TmuxRead", JSONObject().put("name", n).put("lines", 3000).put("ansi", false))
    }
    var termTick by mutableIntStateOf(0)

    private var nextId = 1000
    fun id(): Int = ++nextId

    fun name() = "android-" + Build.MODEL.replace(' ', '-')

    fun connect(ctx: Context, server: String, token: String) {
        appCtx = ctx.applicationContext
        // already linked (or retrying) to this vm: a second connect would drop the live link
        if (token.isEmpty() && server == this.server && (up || connecting)) return
        ctx.getSharedPreferences("bramble", 0).edit().putString("server", server).apply()
        this.server = server
        notPaired = false
        connErr = ""
        connecting = true
        if (connectAt == 0L) connectAt = System.currentTimeMillis()
        val err = Core.connect(ctx.filesDir.absolutePath, server, token, name())
        if (err.isNotEmpty()) { connErr = err; connecting = false }
        startPolling()
    }

    // ---- timings (Settings diagnostics) and the last-known UI shown before the link is up
    var connectAt = 0L
    var firstUpMs by mutableIntStateOf(-1)
    /** Route the link uses now (from core's Path event): direct udp or the n0 relay. */
    var direct by mutableStateOf(false)
    var pathAddr by mutableStateOf("")
    var pathRtt by mutableIntStateOf(-1)
    var dialMs by mutableIntStateOf(-1)
    var attachAt = 0L
    var frameMs by mutableIntStateOf(-1)
    private var prefs: android.content.SharedPreferences? = null
    private val cached = HashMap<String, Long>()
    private fun cache(k: String, v: Any?) {
        val p = prefs ?: return
        val now = System.currentTimeMillis()
        if (now - (cached[k] ?: 0) < 10_000) return
        cached[k] = now
        p.edit().putString("cache.$k", v.toString()).apply()
    }
    private fun restoreCache() {
        val p = prefs ?: return
        for (k in listOf("Machine", "Tmux", "Repos", "Ports")) {
            val s = p.getString("cache.$k", null) ?: continue
            val v: Any = runCatching { if (s.startsWith("[")) JSONArray(s) else JSONObject(s) }.getOrNull() ?: continue
            when (k) {
                "Machine" -> if (machine == null) machine = v as? JSONObject
                "Tmux" -> if (tmux.isEmpty()) tmux = arr(v)
                "Repos" -> if (repos.isEmpty()) repos = arr(v)
                "Ports" -> if (ports.isEmpty()) ports = arr(v)
            }
        }
    }

    fun resume(ctx: Context): Boolean {
        if (prefs == null) { prefs = ctx.getSharedPreferences("bramble", 0); restoreCache() }
        WS.restoreOn = ctx.getSharedPreferences("bramble", 0).getBoolean("restoreOn", true)
        viewOnly = false; ctx.getSharedPreferences("bramble", 0).edit().remove("fitMode").remove("viewOnly").apply()
        // // new key: old installs saved viewOnly=true and got cut-off 190-col sessions
        val s = ctx.getSharedPreferences("bramble", 0).getString("server", null) ?: return false
        if (started) return true
        connect(ctx, s, "")
        return true
    }

    fun forget(ctx: Context) {
        ctx.getSharedPreferences("bramble", 0).edit().remove("server").apply()
        server = ""
    }

    /** Screenshot tests: no native core; outgoing messages are only recorded. */
    var test = false
    val sent = mutableListOf<String>()
    var onSend: ((String) -> Unit)? = null

    private fun raw(s: String) {
        if (test) { sent.add(s); onSend?.invoke(s); return }
        val e = Core.send(s)
        if (e.isNotEmpty()) lastError = e
    }

    fun msg(kind: String, body: JSONObject) = raw(JSONObject().put(kind, body).toString())
    /** Newtype variants like WatchAccounts(bool). */
    fun msg(kind: String, body: Boolean) = raw(JSONObject().put(kind, body).toString())
    /** A variant with no fields, e.g. "ListRepos". */
    fun unit(kind: String) = raw("\"$kind\"")
    /** Round trip in ms, measured with Ping/Pong every Health tick (5 s). */
    var rtt by mutableStateOf(-1)
    fun ping() = raw("{\"Ping\":${System.nanoTime() / 1_000_000}}")

    private fun startPolling() {
        if (started) return
        started = true
        Thread({
            while (true) {
                val s = Core.poll(1000) ?: continue
                val o = try { JSONObject(s) } catch (_: Exception) { continue }
                val k = o.keys().next()
                // Frames are parsed off the main thread; the grid is applied on it.
                if (k == "Frame") {
                    val f = o.getJSONObject(k)
                    main.post { if (f.optInt("session") == openSession) {
                        term.apply(f); termTick++
                        if (attachAt > 0) { frameMs = (System.currentTimeMillis() - attachAt).toInt(); attachAt = 0 }
                    } }
                } else {
                    main.post { handle(k, o.opt(k)) }
                }
            }
        }, "bramble-poll").apply { isDaemon = true; start() }
    }

    private fun arr(v: Any?) = (v as? JSONArray).objs()

    /** Feed one ServerMsg JSON line, as the poll thread would (tests use this). */
    fun feed(line: String) { val o = JSONObject(line); val k = o.keys().next(); if (k == "Frame") { term.apply(o.getJSONObject(k)); termTick++ } else handle(k, o.opt(k)) }

    private fun handle(k: String, v: Any?) {
        when (k) {
            "Conn" -> {
                val c = v as JSONObject
                up = c.optBoolean("up")
                if (up && connectAt > 0 && firstUpMs < 0) firstUpMs = (System.currentTimeMillis() - connectAt).toInt()
                connecting = false
                connErr = c.optString("err")
                if (connErr.contains("not paired")) notPaired = true
                if (up) { bye = ""; openRun?.let { msg("OpenRun", JSONObject().put("run", it)) } }
            }
            "Path" -> {
                val p = v as JSONObject
                direct = p.optBoolean("direct"); pathAddr = p.optString("addr"); pathRtt = p.optInt("rtt", -1)
                p.optInt("dial", 0).let { if (it > 0) dialMs = it }
            }
            "Addrs" -> {}
            "Health" -> { health = v as? JSONObject; ping() }
            "Pong" -> { val t = (v as? Number)?.toLong() ?: v.toString().toLongOrNull() ?: 0L; if (t > 0) rtt = (System.nanoTime() / 1_000_000 - t).toInt() }
            "Bye" -> bye = (v as? JSONObject)?.str("reason") ?: "restarting"
            "Runs" -> runs = arr(v)
            "RunInfo" -> {
                val r = v as JSONObject
                val id = r.optInt("id")
                runs = if (runs.any { it.optInt("id") == id }) runs.map { if (it.optInt("id") == id) r else it } else runs + r
            }
            "Transcript" -> {
                val o = v as JSONObject
                if (o.optInt("run") == openRun) {
                    val start = o.optInt("start")
                    while (blocks.size > start) blocks.removeAt(blocks.size - 1)
                    blocks.addAll(o.optJSONArray("blocks").objs())
                }
            }
            "Block" -> {
                val o = v as JSONObject
                if (o.optInt("run") == openRun) {
                    val i = o.optInt("index")
                    val b = o.optJSONObject("block") ?: JSONObject()
                    if (i < blocks.size) blocks[i] = b else if (i == blocks.size) blocks.add(b)
                }
            }
            "Welcome" -> {
                serverVersion = (v as JSONObject).optInt("version")
                // v26: Claude account slots, pushed on every change
                if (serverVersion >= 26) msg("WatchAccounts", true)
                if (serverVersion >= 28) msg("WatchInbox", true)
                if (serverVersion >= 33) { unit("ListSchedules"); unit("BeamList"); unit("ExtList") }
                if (serverVersion >= 34) { unit("ListDone"); msg("Digest", JSONObject().put("since", 0)) }
                if (serverVersion >= 35) unit("Mesh")
                appCtx?.let { Push.sync(it) }
                val q = onUp.toList(); onUp.clear(); q.forEach { runCatching { it() } }
            }
            "AccountList" -> accounts = (v as JSONArray).let { a -> (0 until a.length()).map { a.getJSONObject(it) } }
            "AccountLoginUrl" -> loginUrl = v as JSONObject
            "Inbox" -> inbox = arr(v)
            "Card" -> { val c = v as JSONObject; cards = cards.filter { it.optLong("id") != c.optLong("id") } + c }
            "CardAnswered" -> {
                val o = v as JSONObject
                val had = cards.any { it.optLong("id") == o.optLong("id") }
                cards = cards.filter { it.optLong("id") != o.optLong("id") }
                if (had && o.str("by") != name()) say(if (o.str("answer").isEmpty()) "card dismissed on ${o.str("by")}" else "answered on ${o.str("by")}")
            }
            "Rails" -> rails = arr(v).associate { r -> r.str("tmux") to (r.optJSONArray("rules")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()) }
            "Schedules" -> schedules = arr(v)
            "JobsDone" -> jobsDone = arr(v)
            "Digest" -> digest = v as JSONObject
            "Mesh" -> mesh = v as JSONObject
            // v41: auto-allow lives on the VM, so it works with the app closed
            "Auto" -> autoAllow = (v as JSONObject).optBoolean("all")
            "Vault" -> vault = arr(v)
            "VaultValue" -> { val o = v as JSONObject; vaultValues[o.str("module") + "/" + o.str("key")] = o.str("value") }
            "ScheduleDone" -> {
                val d = v as JSONObject
                jobsDone = (listOf(d) + jobsDone.filter { it.optLong("id") != d.optLong("id") }).take(100)
                say((if (d.optBoolean("ok")) "done: " else "failed: ") + d.str("what"), bad = !d.optBoolean("ok"))
            }
            "Beam" -> { val o = v as JSONObject; beamDir = o.str("dir"); beam = arr(o.opt("files")) }
            "Heard" -> { val o = v as JSONObject; heard = heard + (o.str("tmux") to o.optLong("at")) }
            "TaskExtras" -> taskExtras = arr(v).associateBy { it.optInt("id") }
            "Ext" -> exts = arr((v as JSONObject).opt("exts"))
            "Show" -> { val o = v as JSONObject; showWeb(o.str("title").ifEmpty { "preview" }, o.optInt("port"), o.str("url")) }
            "PushResult" -> { val o = v as JSONObject; say(o.str("msg").ifEmpty { if (o.optBoolean("ok")) "push sent" else "push failed" }, bad = !o.optBoolean("ok")) }
            "AccountDone" -> { val o = v as JSONObject; say(o.str("msg"), bad = !o.optBoolean("ok")) }
            "Machine" -> { machine = v as? JSONObject; lastSeen = System.currentTimeMillis() / 1000; cache(k, v) }
            "Tmux" -> { tmux = arr(v); tmuxLoaded = true; cache(k, v) }
            "Repos" -> { repos = arr(v); cache(k, v) }
            "Ports" -> { ports = arr(v); cache(k, v) }
            "Procs" -> procs = arr(v)
            "Units" -> units = arr(v)
            "Net" -> net = v as? JSONObject
            "Notify" -> { notes.add(0, v as JSONObject); while (notes.size > 50) notes.removeAt(notes.size - 1) }
            "Spawned" -> {
                val id = (v as JSONObject).optInt("session")
                val want = wantOpen ?: return
                wantOpen = null
                term.reset()
                openTitle = want
                openSession = id
                msg("Subscribe", JSONObject().put("session", id))
                fetchHistory()
            }
            "TmuxHistory" -> {
                val o = v as JSONObject
                if (o.str("name") == openTitle) {
                    // drop the visible screen at the end: the live frame draws that part
                    val l = o.str("text").split('\n')
                    hist = l.dropLast(term.rows.coerceAtMost(l.size)); histAt = System.currentTimeMillis()
                    termTick++
                }
                last[k] = o
            }
            "Exited" -> {
                if ((v as JSONObject).optInt("session") == openSession) term.exited = true
                termTick++
            }
            "Artifacts" -> {
                val o = v as JSONObject
                artifactsBase = o.optString("base")
                artifacts = o.optJSONArray("items").objs()
                artifactsState = "done"
            }
            "ExecOut" -> {
                val o = v as JSONObject
                val id = o.optInt("id")
                val d = o.optJSONArray("data")
                val b = ByteArray(d?.length() ?: 0) { d!!.optInt(it).toByte() }
                streams[id] = ((streams[id] ?: "") + String(b)).takeLast(200_000)
            }
            "ExecDone" -> {
                val o = v as JSONObject
                streamDone[o.optInt("id")] = when {
                    o.optBoolean("timed_out") -> "timed out"
                    o.isNull("code") -> "killed"
                    else -> "exit ${o.optInt("code")}"
                }
            }
            "TailLines" -> {
                val o = v as JSONObject
                val id = o.optInt("id")
                val l = o.optJSONArray("lines")
                val add = (0 until (l?.length() ?: 0)).joinToString("") { l!!.optString(it) + "\n" }
                streams[id] = ((streams[id] ?: "") + add).takeLast(200_000)
            }
            "TailEnd" -> {
                val o = v as JSONObject
                streamDone[o.optInt("id")] = o.str("error").ifEmpty { "ended" }
            }
            "Error" -> {
                lastError = v.toString()
                wantOpen = null
                last["Error"] = JSONObject().put("value", v.toString())
                hooks["Error"]?.invoke(last["Error"]!!)
            }
            else -> {
                val o = when (v) {
                    is JSONObject -> v
                    is JSONArray -> JSONObject().put("items", v)
                    else -> JSONObject().put("value", v?.toString() ?: "")
                }
                last[k] = o
                hooks[k]?.invoke(o)
            }
        }
    }

    // ---- sessions ----

    fun attach(name: String) {
        wantOpen = name
        attachAt = System.currentTimeMillis()
        // the phone always sets its own size: "view only" made tmux crop a 190-column window to our 45 columns
        msg("AttachTmux", JSONObject().put("name", name))
    }

    /** Re-attach the open session in the other size mode. */
    fun toggleSize(ctx: Context) {
        viewOnly = !viewOnly
        ctx.getSharedPreferences("bramble", 0).edit().putBoolean("fitMode", viewOnly).apply()
        val name = openTitle
        if (openSession != null && name.isNotEmpty()) { closeTerm(); attach(name) }
    }

    fun newTmux(name: String, cwd: String, cmd: List<String>, account: String = "") {
        wantOpen = name
        if (account.isNotEmpty() && account != "default" && serverVersion >= 26)
            msg("NewTmuxAs", JSONObject().put("name", name).put("cwd", cwd).put("cmd", JSONArray(cmd)).put("account", account))
        else msg("NewTmux", JSONObject().put("name", name).put("cwd", cwd).put("cmd", JSONArray(cmd)))
    }

    // ---- v26 accounts ----
    var accounts by mutableStateOf(listOf<JSONObject>())
    /** {id, url, tmux}: an OAuth link the login tmux printed. */
    var loginUrl by mutableStateOf<JSONObject?>(null)
    fun accountOf(tmux: String) = accounts.firstOrNull { a -> a.optJSONArray("sessions")?.let { s -> (0 until s.length()).any { s.optString(it) == tmux } } == true }
    fun label(id: String) = accounts.firstOrNull { it.str("id") == id }?.str("label")?.ifEmpty { id } ?: id

    /** Leave the terminal. Killing our PTY only detaches the tmux client. */
    fun closeTerm() {
        openSession?.let {
            msg("Unsubscribe", JSONObject().put("session", it))
            msg("Kill", JSONObject().put("session", it))
        }
        openSession = null
        hist = emptyList()
    }

    fun input(bytes: ByteArray) {
        val id = openSession ?: return
        val a = JSONArray()
        for (b in bytes) a.put(b.toInt() and 0xff)
        msg("Input", JSONObject().put("session", id).put("data", a))
    }

    fun resize(cols: Int, rows: Int) {
        val id = openSession ?: return
        msg("Resize", JSONObject().put("session", id).put("cols", cols).put("rows", rows))
    }

    fun scroll(offset: Int) {
        val id = openSession ?: return
        msg("Scroll", JSONObject().put("session", id).put("offset", offset))
    }

    // ---- agent runs ----

    fun openRun(id: Int) {
        openRun?.let { if (it != id) msg("CloseRun", JSONObject().put("run", it)) }
        blocks.clear(); openRun = id
        msg("OpenRun", JSONObject().put("run", id))
    }

    fun closeRun() {
        openRun?.let { msg("CloseRun", JSONObject().put("run", it)) }
        openRun = null; blocks.clear()
    }

    fun startRun(kind: String, cwd: String, prompt: String, model: String?) {
        val b = JSONObject().put("kind", kind).put("cwd", cwd).put("prompt", prompt).put("task", JSONObject.NULL)
            .put("model", model ?: JSONObject.NULL)
        msg("StartRun", b)
    }

    // ---- request helpers ----

    /** Send a request and clear its old reply so the screen shows loading. */
    /** One line: what the phone sees right now. */
    fun diag(): String = "app ${BuildConfig.VERSION_NAME} · server v$serverVersion · " +
        (if (up) "link up" else if (connecting) "connecting" else "offline") + (if (rtt >= 0) " · ${rtt}ms" else "") +
        (if (pathAddr.isNotEmpty()) " · ${if (direct) "direct" else "relay"} $pathAddr ${pathRtt}ms" else "") + (if (dialMs >= 0) " · dial ${dialMs}ms" else "") +
        (if (lastSeen > 0) " · last msg ${ago(lastSeen).ifEmpty { "now" }}" else "") +
        (if (firstUpMs >= 0) " · link up in ${firstUpMs}ms" else "") + (if (frameMs >= 0) " · first frame ${frameMs}ms" else "")

    /** Everything worth pasting into a bug report (no tokens or keys). */
    fun report(ctx: android.content.Context): String {
        val d = ctx.resources.displayMetrics
        val cfg = ctx.resources.configuration
        return buildString {
            appendLine(diag())
            appendLine("server: ${server.take(12)}…  sessions: ${tmux.size}  open: ${openTitle.ifEmpty { "-" }}")
            appendLine("android ${android.os.Build.VERSION.RELEASE} (sdk ${android.os.Build.VERSION.SDK_INT}) · ${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}")
            appendLine("screen ${cfg.screenWidthDp}x${cfg.screenHeightDp}dp · density ${d.density} · font scale ${cfg.fontScale}")
            appendLine("tab ${Nav.tab} · viewOnly $viewOnly")
            if (lastError.isNotEmpty()) appendLine("last error: $lastError")
        }
    }

    /** Same as [ask] for a variant with no fields (sent as a bare string, a `{}` body is rejected). */
    fun askUnit(kind: String, reply: String) { last.remove(reply); last.remove("Error"); unit(kind) }

    /** One-line message the shell shows for a few seconds: errors and "copied"-style confirmations. */
    var toast by mutableStateOf("")
    var toastBad by mutableStateOf(false)
    var toastAt = 0L
    var said = 0
    fun say(s: String, bad: Boolean = false) { said++; toast = s; toastBad = bad; toastAt = System.currentTimeMillis() }

    fun ask(kind: String, reply: String, body: JSONObject) {
        last.remove(reply); last.remove("Error")
        msg(kind, body)
    }

    fun exec(cwd: String, cmd: String): Int {
        val id = id()
        streams[id] = ""; streamDone.remove(id)
        msg("Exec", JSONObject().put("id", id).put("cwd", cwd).put("cmd", cmd).put("timeout_s", 600))
        return id
    }

    fun tail(source: String): Int {
        val id = id()
        streams[id] = ""; streamDone.remove(id)
        msg("Tail", JSONObject().put("id", id).put("source", source).put("lines", 300))
        return id
    }

    fun tailStop(id: Int) = msg("TailStop", JSONObject().put("id", id))

    fun loadArtifacts() {
        artifactsState = "loading"
        msg("Artifacts", JSONObject().put("days", 30).put("max", 300))
    }

    private val fwd = HashMap<Int, Int>()
    /** A local port tunnelled to `vmPort` on the VM. Call off the main thread. */
    fun forward(vmPort: Int): Int = synchronized(fwd) {
        fwd[vmPort]?.let { return it }
        if (test) return -1
        val p = Core.forward(vmPort)
        if (p > 0) fwd[vmPort] = p
        p
    }

    /** herd-serve's URL for `rel`, reachable here through the tunnel. Call off the main thread. */
    fun artifactUrl(rel: String): String? {
        val p = forward(8421)
        if (p <= 0) return null
        return artifactsBase.replace("127.0.0.1:8421", "127.0.0.1:$p") + rel
    }
}
