package dev.bramble.app

import android.os.Looper
import org.json.JSONObject

fun res(n: String) = Link::class.java.classLoader!!.getResource(n).readText()

/** Live VM data + canned replies, shared by the screenshot and tap tests. */
fun loadFixtures() {
    Link.test = true
    Link.toast = ""; Link.lastError = ""
    Link.server = "test"
    Link.openRun = null; Link.blocks.clear(); Link.openSession = null
    Nav.web = null; Nav.file = null; Nav.back.clear(); WS.launch = null; WS.menu = null; Link.viewOnly = false; Link.term.reset()
    res("live.jsonl").lines().filter { it.isNotBlank() }.forEach { Link.feed(it) }
    Nav.repo = "/home/herd/work/bramble"
    val replies = JSONObject(res("replies.json"))
    Link.onSend = { s ->
        val req = if (s.startsWith("{")) JSONObject(s) else null
        val kind = req?.keys()?.next() ?: s.trim('"')
        replies.optJSONObject(kind)?.let { r ->
            val rk = r.keys().next()
            val body = JSONObject(r.getJSONObject(rk).toString())
            req?.optJSONObject(kind)?.opt("id")?.let { body.put("id", it) }
            // a diff answers for whatever file was asked
            if (kind == "GitDiff") req!!.getJSONObject(kind).getString("path").let { p -> body.put("path", p); body.optJSONObject("diff")?.put("path", p) }
            android.os.Handler(Looper.getMainLooper()).post { Link.feed(JSONObject().put(rk, body).toString()) }
        }
    }
}
