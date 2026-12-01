package dev.bramble.app

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.io.InputStream
import java.io.OutputStream

/**
 * Upload and download in 1 MiB pieces over ReadChunk / WriteChunk (server cap 4 MiB),
 * one transfer at a time, with progress for the UI. Same shape as brambler's transfer.rs.
 */
object Transfer {
    private const val PIECE = 1 shl 20

    var label by mutableStateOf("") // "uploading x.png" / "downloading y"
    var done by mutableStateOf(0L)
    var total by mutableStateOf(0L)
    var result by mutableStateOf("") // last outcome, shown once
    val busy get() = label.isNotEmpty()

    private fun bytes(d: JSONArray?) = ByteArray(d?.length() ?: 0) { d!!.optInt(it).toByte() }
    private fun arr(b: ByteArray, n: Int) = JSONArray().apply { for (i in 0 until n) put(b[i].toInt() and 0xff) }

    private fun finish(msg: String) {
        for (k in listOf("Chunk", "ChunkAck", "ChunkErr", "Wrote", "Error")) Link.hooks.remove(k)
        label = ""; result = msg
    }

    fun nameOf(ctx: Context, uri: Uri): String =
        ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        } ?: uri.lastPathSegment?.substringAfterLast('/') ?: "upload"

    /** Phone file → `dir/name` on the VM. */
    fun upload(ctx: Context, uri: Uri, dir: String, onDone: () -> Unit = {}) {
        if (busy) return
        val name = nameOf(ctx, uri)
        val path = dir.trimEnd('/') + "/" + name
        val input: InputStream = ctx.contentResolver.openInputStream(uri) ?: run { result = "couldn't open $name"; return }
        total = ctx.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { if (it.moveToFirst()) it.getLong(0) else 0L } ?: 0L
        done = 0; label = "uploading $name"; result = ""
        val buf = ByteArray(PIECE)
        fun next() {
            var n = 0
            while (n < PIECE) { val r = input.read(buf, n, PIECE - n); if (r < 0) break; n += r }
            val last = n < PIECE
            Link.msg("WriteChunk", JSONObject().put("path", path).put("offset", done).put("data", arr(buf, n)).put("last", last))
            done += n
            if (last) input.close()
        }
        Link.hooks["ChunkAck"] = { if (it.str("path") == path) next() }
        Link.hooks["Wrote"] = { if (it.str("path").endsWith("/$name")) { finish("uploaded $name (${human(done)})"); onDone() } }
        Link.hooks["ChunkErr"] = { input.close(); finish("upload failed: " + it.str("error")) }
        Link.hooks["Error"] = { input.close(); finish("upload failed: " + it.str("value")) }
        next()
    }

    /** VM file → a place the user picked on the phone. */
    fun download(ctx: Context, path: String, uri: Uri) {
        if (busy) return
        val out: OutputStream = ctx.contentResolver.openOutputStream(uri) ?: run { result = "couldn't write there"; return }
        val name = path.substringAfterLast('/')
        done = 0; total = 0; label = "downloading $name"; result = ""
        fun ask() = Link.msg("ReadChunk", JSONObject().put("path", path).put("offset", done).put("len", PIECE))
        Link.hooks["Chunk"] = { c ->
            if (c.str("path") == path || c.str("path").endsWith("/$name")) {
                val b = bytes(c.optJSONArray("data"))
                out.write(b); done += b.size; total = c.optLong("size")
                if (c.optBoolean("eof") || b.isEmpty()) { out.close(); finish("saved $name (${human(done)})") } else ask()
            }
        }
        Link.hooks["ChunkErr"] = { out.close(); finish("download failed: " + it.str("error")) }
        Link.hooks["Error"] = { out.close(); finish("download failed: " + it.str("value")) }
        ask()
    }
}
