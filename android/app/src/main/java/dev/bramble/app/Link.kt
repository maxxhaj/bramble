package dev.bramble.app

import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject

data class Tmux(
    val name: String, val cwd: String, val command: String,
    val agent: String?, val status: String, val attached: Int,
)

data class Machine(
    val host: String, val cpu: Double, val cores: Int,
    val memUsed: Long, val memTotal: Long, val diskUsed: Long, val diskTotal: Long,
)

data class Artifact(val rel: String, val kind: String, val project: String, val size: Long, val mtime: Long)

/** App-wide state, fed by one thread that polls bramble-core. */
object Link {
    private val main = Handler(Looper.getMainLooper())
    private var started = false

    var server by mutableStateOf("")
    var up by mutableStateOf(false)
    var connecting by mutableStateOf(false)
    var connErr by mutableStateOf("")
    var notPaired by mutableStateOf(false)
    var lastError by mutableStateOf("")
    var machine by mutableStateOf<Machine?>(null)
    val tmux = mutableStateListOf<Tmux>()
    var tmuxLoaded by mutableStateOf(false)

    var artifactsBase by mutableStateOf("")
    val artifacts = mutableStateListOf<Artifact>()
    var artifactsState by mutableStateOf("idle") // idle | loading | done

    /** Set when we asked to attach/create; the next Spawned opens it. */
    var wantOpen: String? = null
    var openSession by mutableStateOf<Int?>(null)
    var openTitle by mutableStateOf("")

    val term = Term()
    var termTick by mutableIntStateOf(0)

    fun name() = "android-" + Build.MODEL.replace(' ', '-')

    fun connect(ctx: Context, server: String, token: String) {
        ctx.getSharedPreferences("bramble", 0).edit().putString("server", server).apply()
        this.server = server
        notPaired = false
        connErr = ""
        connecting = true
        val err = Core.connect(ctx.filesDir.absolutePath, server, token, name())
        if (err.isNotEmpty()) { connErr = err; connecting = false }
        startPolling()
    }

    fun resume(ctx: Context): Boolean {
        val s = ctx.getSharedPreferences("bramble", 0).getString("server", null) ?: return false
        if (started) return true
        connect(ctx, s, "")
        return true
    }

    fun forget(ctx: Context) {
        ctx.getSharedPreferences("bramble", 0).edit().remove("server").apply()
        server = ""
    }

    fun send(j: JSONObject) {
        val e = Core.send(j.toString())
        if (e.isNotEmpty()) lastError = e
    }

    fun msg(kind: String, body: JSONObject) = send(JSONObject().put(kind, body))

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
                    main.post { if (f.optInt("session") == openSession) { term.apply(f); termTick++ } }
                } else {
                    main.post { handle(k, o.opt(k)) }
                }
            }
        }, "bramble-poll").apply { isDaemon = true; start() }
    }

    private fun handle(k: String, v: Any?) {
        when (k) {
            "Conn" -> {
                val c = v as JSONObject
                up = c.optBoolean("up")
                connecting = false
                connErr = c.optString("err")
                if (connErr.contains("not paired")) notPaired = true
            }
            "Machine" -> {
                val m = v as JSONObject
                machine = Machine(
                    m.optString("host"), m.optDouble("cpu"), m.optInt("cores"),
                    m.optLong("mem_used"), m.optLong("mem_total"), m.optLong("disk_used"), m.optLong("disk_total"),
                )
            }
            "Tmux" -> {
                val a = v as JSONArray
                val l = (0 until a.length()).map { i ->
                    val t = a.getJSONObject(i)
                    Tmux(
                        t.optString("name"), t.optString("cwd"), t.optString("command"),
                        if (t.isNull("agent")) null else t.optString("agent"),
                        t.optString("status"), t.optInt("attached"),
                    )
                }
                tmux.clear(); tmux.addAll(l); tmuxLoaded = true
            }
            "Spawned" -> {
                val id = (v as JSONObject).optInt("session")
                val want = wantOpen ?: return
                wantOpen = null
                term.reset()
                openTitle = want
                openSession = id
                msg("Subscribe", JSONObject().put("session", id))
            }
            "Exited" -> {
                if ((v as JSONObject).optInt("session") == openSession) term.exited = true
                termTick++
            }
            "Artifacts" -> {
                val o = v as JSONObject
                artifactsBase = o.optString("base")
                val a = o.getJSONArray("items")
                artifacts.clear()
                artifacts.addAll((0 until a.length()).map { i ->
                    val x = a.getJSONObject(i)
                    Artifact(x.optString("rel"), x.optString("kind"), x.optString("project"), x.optLong("size"), x.optLong("mtime"))
                })
                artifactsState = "done"
            }
            "Error" -> {
                lastError = v.toString()
                wantOpen = null
            }
        }
    }

    fun attach(name: String) {
        wantOpen = name
        msg("AttachTmux", JSONObject().put("name", name))
    }

    fun newTmux(name: String, cmd: List<String>) {
        wantOpen = name
        msg("NewTmux", JSONObject().put("name", name).put("cwd", "~/work").put("cmd", JSONArray(cmd)))
    }

    fun close() {
        openSession?.let { msg("Unsubscribe", JSONObject().put("session", it)) }
        openSession = null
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

    fun loadArtifacts() {
        artifactsState = "loading"
        msg("Artifacts", JSONObject().put("days", 30).put("max", 300))
    }

    private var filesPort = 0
    /** herd-serve's URL for `rel`, reachable here through the tunnel. Call off the main thread. */
    fun artifactUrl(rel: String): String? {
        if (filesPort <= 0) filesPort = Core.forward(8421)
        if (filesPort <= 0) return null
        return artifactsBase.replace("127.0.0.1:8421", "127.0.0.1:$filesPort") + rel
    }
}
