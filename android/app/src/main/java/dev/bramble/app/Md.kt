package dev.bramble.app

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// Markdown for agent replies, the same subset the Mac draws: headings, lists, tasks, quotes, tables, code cards, bold/italic/`code`/links.

private fun AnnotatedString.Builder.span(s: String, i: Int, open: String, st: SpanStyle): Int {
    if (!s.startsWith(open, i)) return -1
    val end = s.indexOf(open, i + open.length)
    if (end <= i + open.length) return -1
    withStyle(st) { append(s.substring(i + open.length, end)) }
    return end + open.length
}

/** Inline marks. An unclosed marker stays plain text, so half-streamed `**bo` never flickers. */
internal fun inlineMd(s: String): AnnotatedString = buildAnnotatedString {
    val bold = SpanStyle(fontWeight = FontWeight.Bold, color = Color(0xFFE6EDF3))
    val code = SpanStyle(color = Color(0xFFE0A878), background = H.PANEL_HI)
    val ital = SpanStyle(fontStyle = FontStyle.Italic)
    val link = SpanStyle(color = Color(0xFF58A6FF))
    var i = 0
    while (i < s.length) {
        var j = span(s, i, "**", bold)
        if (j < 0) j = span(s, i, "`", code)
        if (j < 0) j = span(s, i, "*", ital)
        if (j >= 0) { i = j; continue }
        if (s[i] == '[') {
            val c = s.indexOf(']', i)
            if (c > i && s.startsWith("](", c)) {
                val e = s.indexOf(')', c)
                if (e > c) { withStyle(link) { append(s.substring(i + 1, c)) }; i = e + 1; continue }
            }
        }
        append(s[i]); i++
    }
}

private val NUM = Regex("^(\\d+)\\. (.*)")

private fun special(t: String) =
    t.isEmpty() || t.startsWith("#") || t.startsWith("- ") || t.startsWith("* ") || t.startsWith("|") ||
        t.startsWith("```") || t.startsWith("> ") || NUM.matches(t) || t == "---"

@Composable
fun Md(src: String, size: TextUnit = 12.sp) {
    val clip = LocalClipboardManager.current
    val lines = src.lines()
    val lh = size * 1.5f
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        var i = 0
        while (i < lines.size) {
            val l = lines[i]
            val t = l.trimStart()
            val indent = ((l.length - t.length) / 2).coerceAtMost(4)
            if (t.isEmpty()) { i++; continue }
            if (t.startsWith("```")) {
                val lang = t.removePrefix("```").trim()
                val code = StringBuilder()
                i++
                while (i < lines.size && !lines[i].trimStart().startsWith("```")) { code.append(lines[i]).append('\n'); i++ }
                i++
                val txt = code.toString().trimEnd()
                Column(Modifier.fillMaxWidth().background(H.PANEL, RoundedCornerShape(6.dp)).border(1.dp, H.LINE, RoundedCornerShape(6.dp))) {
                    Row(Modifier.fillMaxWidth().padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        T(lang.ifEmpty { "code" }, H.FAINT, 10.sp, modifier = Modifier.weight(1f))
                        Box(Modifier.heightIn(min = 32.dp).clickable { clip.setText(AnnotatedString(txt)); Link.say("copied") }.padding(horizontal = 10.dp), contentAlignment = Alignment.Center) {
                            T("copy", H.MUTED, 10.sp)
                        }
                    }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(H.LINE))
                    Text(txt, color = H.FG, fontSize = 11.sp, fontFamily = H.Mono, modifier = Modifier.horizontalScroll(rememberScrollState()).padding(10.dp))
                }
            } else if (t.startsWith("|")) {
                val rows = ArrayList<List<String>>()
                while (i < lines.size && lines[i].trimStart().startsWith("|")) {
                    rows.add(lines[i].trim().trim('|').split("|").map { it.trim() })
                    i++
                }
                val rule = rows.size > 1 && rows[1].all { c -> c.isNotEmpty() && c.all { it == '-' || it == ':' } }
                val body = if (rule) rows.filterIndexed { k, _ -> k != 1 } else rows
                Column(Modifier.fillMaxWidth().border(1.dp, H.LINE, RoundedCornerShape(6.dp))) {
                    body.forEachIndexed { k, r ->
                        if (k > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(H.LINE))
                        val head = k == 0 && rule
                        Row(Modifier.fillMaxWidth().background(if (head) H.PANEL_HI else Color.Transparent).padding(horizontal = 8.dp, vertical = 5.dp)) {
                            r.forEach { c ->
                                Text(
                                    inlineMd(c), color = if (head) H.FG else H.MUTED, fontSize = (size.value - 1f).sp, fontFamily = H.Mono,
                                    fontWeight = if (head) FontWeight.Bold else FontWeight.Normal, modifier = Modifier.weight(1f).padding(end = 6.dp),
                                )
                            }
                        }
                    }
                }
            } else if (t.startsWith("#")) {
                val n = t.takeWhile { it == '#' }.length
                val sz = when (n) { 1 -> size * 1.25f; 2 -> size * 1.12f; else -> size }
                Text(inlineMd(t.trimStart('#').trim()), color = Color(0xFFE6EDF3), fontSize = sz, fontWeight = FontWeight.Bold, fontFamily = H.Mono, modifier = Modifier.padding(top = 4.dp))
                i++
            } else if (t == "---") {
                Box(Modifier.fillMaxWidth().height(1.dp).background(H.LINE)); i++
            } else if (t.startsWith("> ")) {
                Row(Modifier.fillMaxWidth()) {
                    Box(Modifier.width(2.dp).height(lh.value.dp).background(H.GREEN.copy(alpha = .5f)))
                    Text(inlineMd(t.removePrefix("> ")), color = H.MUTED, fontSize = size, fontFamily = H.Mono, lineHeight = lh, modifier = Modifier.padding(start = 10.dp))
                }
                i++
            } else if (t.startsWith("- ") || t.startsWith("* ") || NUM.matches(t)) {
                val m = NUM.find(t)
                var rest = if (m != null) m.groupValues[2] else t.substring(2)
                var mark = if (m != null) m.groupValues[1] + "." else "•"
                var done = false
                if (m == null) {
                    if (rest.startsWith("[ ] ")) { mark = "[ ]"; rest = rest.substring(4) }
                    else if (rest.startsWith("[x] ") || rest.startsWith("[X] ")) { mark = "[x]"; rest = rest.substring(4); done = true }
                }
                Row(Modifier.fillMaxWidth().padding(start = (indent * 14).dp)) {
                    Text(mark, color = if (done) H.GREEN else H.MUTED, fontSize = size, fontFamily = H.Mono, modifier = Modifier.width(if (mark.length > 2) 30.dp else 20.dp))
                    Text(inlineMd(rest), color = if (done) H.MUTED else H.FG, fontSize = size, fontFamily = H.Mono, lineHeight = lh, modifier = Modifier.weight(1f))
                }
                i++
            } else {
                val p = StringBuilder(t)
                i++
                while (i < lines.size && !special(lines[i].trimStart())) { p.append(' ').append(lines[i].trim()); i++ }
                Text(inlineMd(p.toString()), color = H.FG, fontSize = size, fontFamily = H.Mono, lineHeight = lh)
            }
        }
    }
}
