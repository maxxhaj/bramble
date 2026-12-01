package dev.bramble.app

import org.json.JSONArray
import org.json.JSONObject

/** One cell: its text (a codepoint or a cluster), style, and whether it is 2 wide. */
class Cell(val text: String, val fg: Int, val bg: Int, val flags: Int, val wide: Boolean)

/**
 * The terminal screen, kept exactly as the server sends it. The server decides
 * cell widths (WIDE / CLUSTER flags), so we never guess with our own tables.
 * Colors are packed: -1 = default, 0..255 = indexed, else 0x01RRGGBB.
 */
class Term {
    var cols = 0; private set
    var rows = 0; private set
    var lines: Array<List<Cell>> = emptyArray(); private set
    var curRow = 0; var curCol = 0; var curVisible = false
    var offset = 0; var history = 0
    var altScreen = false; var mouse = false
    var title = ""
    var exited = false
    var seq = -1L

    fun reset() {
        cols = 0; rows = 0; lines = emptyArray(); seq = -1; exited = false
        offset = 0; history = 0; title = ""
    }

    fun apply(f: JSONObject) {
        val c = f.optInt("cols"); val r = f.optInt("rows")
        if (f.optBoolean("full") || c != cols || r != rows) {
            cols = c; rows = r
            lines = Array(r) { emptyList() }
        }
        seq = f.optLong("seq")
        f.optJSONObject("cursor")?.let {
            curRow = it.optInt("row"); curCol = it.optInt("col"); curVisible = it.optBoolean("visible")
        }
        title = f.optString("title", title)
        offset = f.optInt("offset"); history = f.optInt("history")
        altScreen = f.optBoolean("alt_screen"); mouse = f.optBoolean("mouse")
        val ch = f.optJSONArray("changed") ?: return
        for (i in 0 until ch.length()) {
            val pair = ch.getJSONArray(i)
            val row = pair.getInt(0)
            if (row !in 0 until rows) continue
            lines[row] = parseRow(pair.getJSONObject(1).optJSONArray("runs") ?: JSONArray())
        }
    }

    private fun parseRow(runs: JSONArray): List<Cell> {
        val out = ArrayList<Cell>(cols)
        for (i in 0 until runs.length()) {
            val run = runs.getJSONObject(i)
            val text = run.optString("text")
            val st = run.optJSONObject("style")
            val fg = color(st?.opt("fg")); val bg = color(st?.opt("bg"))
            val flags = st?.optInt("flags") ?: 0
            val wide = flags and WIDE != 0
            if (wide || flags and CLUSTER != 0) {
                out.add(Cell(text, fg, bg, flags, wide))
                if (wide) out.add(Cell("", fg, bg, flags, false)) // the spacer half
            } else {
                var k = 0
                while (k < text.length) {
                    val cp = text.codePointAt(k)
                    val n = Character.charCount(cp)
                    out.add(Cell(text.substring(k, k + n), fg, bg, flags, false))
                    k += n
                }
            }
        }
        return out
    }

    private fun color(v: Any?): Int = when (v) {
        is JSONObject -> when {
            v.has("Indexed") -> v.optInt("Indexed")
            v.has("Rgb") -> v.optJSONArray("Rgb")!!.let {
                0x01000000 or (it.optInt(0) shl 16) or (it.optInt(1) shl 8) or it.optInt(2)
            }
            else -> -1
        }
        else -> -1 // "Default"
    }

    companion object {
        const val BOLD = 1; const val ITALIC = 2; const val UNDERLINE = 4; const val INVERSE = 8
        const val DIM = 16; const val STRIKE = 32; const val WIDE = 64; const val CLUSTER = 128

        private val base16 = intArrayOf(
            0x2a2a2a, 0xe0605a, 0x8fb67a, 0xd9a441, 0xc98f5f, 0xd48a8a, 0xb5a98a, 0xcdbfb3,
            0x5e5955, 0xff8a80, 0xa9d494, 0xf0c26a, 0xe0a878, 0xe6a3a3, 0xd8c9a3, 0xf4eae0,
        )

        /** ARGB for a packed color; `fallback` is used for -1. */
        fun argb(c: Int, fallback: Int): Int {
            val rgb = when {
                c < 0 -> return fallback
                c < 16 -> base16[c]
                c < 232 -> {
                    val i = c - 16
                    val l = intArrayOf(0, 95, 135, 175, 215, 255)
                    (l[i / 36] shl 16) or (l[(i / 6) % 6] shl 8) or l[i % 6]
                }
                c < 256 -> { val g = 8 + (c - 232) * 10; (g shl 16) or (g shl 8) or g }
                else -> c and 0xFFFFFF
            }
            return (0xFF shl 24) or rgb
        }
    }
}
