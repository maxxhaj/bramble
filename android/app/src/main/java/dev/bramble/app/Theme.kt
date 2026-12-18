package dev.bramble.app

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The Mac client's Hades theme (crates/brambler/src/view.rs), one to one:
 * near-black panels, bone text, crimson only on focus / selection / primary.
 */
object H {
    val BG = Color(0xFF0B0D1A)
    val FG = Color(0xFFF1EBDD)
    val PANEL = Color(0xFF11142A)
    val PANEL_HI = Color(0xFF1B1F3D)
    val LINE = Color(0xFF262B4D)
    val MUTED = Color(0xFF9FA2BF)
    val FAINT = Color(0xFF5F6486)
    val ACCENT = Color(0xFFF2C14E)
    val GREEN = Color(0xFF6FD3A0)
    val AMBER = Color(0xFF8CB4FF)
    val RED = Color(0xFFFF6A55)
    val COPPER = Color(0xFFC98F5F)
    val STEEL = Color(0xFFC6C8DC)
    /** the wolf dial's disk on Home */
    val MOON = Color(0xFFA8A39D)
    val GOLD = Color(0xFFF2C14E)
    val BRONZE = Color(0xFF3B4170)
    val CLAUDE = Color(0xFFD97757)
    val AGY = Color(0xFFF0D9A0)

    /** The Mac's voice for chrome; code, paths and numbers stay in Krypton (Marcellus's zero looks like an O). */
    val Ui = FontFamily(Font(R.font.marcellus_regular, FontWeight.Normal))

    val Mono = FontFamily(
        Font(R.font.krypton_light, FontWeight.Light),
        Font(R.font.krypton_regular, FontWeight.Normal),
        Font(R.font.krypton_semibold, FontWeight.SemiBold),
        Font(R.font.krypton_bold, FontWeight.Bold),
    )

    fun status(s: String): Color = when (s) {
        "NeedsYou" -> RED
        "Working" -> AMBER
        "Idle" -> GREEN
        else -> MUTED
    }
    fun statusWord(s: String): String = when (s) {
        "NeedsYou" -> "needs you"
        "Working" -> "working"
        "Idle" -> "idle"
        else -> ""
    }
}

/** Body text in the one font the Mac uses everywhere. */
@Composable
fun T(
    text: String,
    color: Color = H.FG,
    size: TextUnit = 13.sp,
    weight: FontWeight = FontWeight.Normal,
    modifier: Modifier = Modifier,
    maxLines: Int = 1,
) = Text(
    text, color = color, fontSize = size, fontWeight = weight, fontFamily = if (codeLike(text)) H.Mono else H.Ui,
    maxLines = maxLines, overflow = TextOverflow.Ellipsis, modifier = modifier,
)

// ponytail: one heuristic instead of a font argument at every call site; paths, ids and mostly-numeric text read as code
internal fun codeLike(t: String) = t.any { it == '/' || it == '_' || it == '~' || it == '$' } || (t.isNotEmpty() && t.count { it.isDigit() } * 2 >= t.length)

/** 10px uppercase section label (view.rs `label`). */
@Composable
fun Label(text: String, modifier: Modifier = Modifier, color: Color = H.FAINT) =
    T(text.uppercase(), color, 10.5.sp, FontWeight.SemiBold, modifier)

/**
 * A Lucide icon, or its wolf version where the Mac uses one (brand.rs
 * wolf_for): drawn 1.18x, Claude and agy keep their own colours.
 */
@Composable
fun Ico(name: String, size: Dp = 16.dp, color: Color = H.MUTED, modifier: Modifier = Modifier) {
    val ctx = LocalContext.current
    val key = name.replace('-', '_')
    val wolf = remember(key) { ctx.resources.getIdentifier("ic_w_$key", "drawable", ctx.packageName) }
    val id = if (wolf != 0) wolf else remember(key) { ctx.resources.getIdentifier("ic_$key", "drawable", ctx.packageName) }
    if (id == 0) return
    val tint = when (name) { "bot" -> H.CLAUDE; "sparkles" -> H.AGY; else -> color }
    Icon(painterResource(id), null, tint = tint, modifier = modifier.size(if (wolf != 0) size * 1.18f else size))
}

/** Solid square status pip. */
@Composable
fun Pip(color: Color, size: Dp = 7.dp) = Box(Modifier.size(size).background(color))

/** panel(): p12, radius 10, PANEL at .82, LINE border. */
@Composable
fun Panel(modifier: Modifier = Modifier, title: String? = null, sub: String? = null, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier
            .fillMaxWidth()
            .background(H.PANEL.copy(alpha = .82f), RoundedCornerShape(10.dp))
            .border(1.dp, H.LINE, RoundedCornerShape(10.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (title != null) Row(verticalAlignment = Alignment.CenterVertically) {
            Label(title)
            if (sub != null) T("  ·  $sub", H.FAINT, 10.5.sp, modifier = Modifier.weight(1f))
        }
        content()
    }
}

/** Square keycap button: LINE border (ACCENT when primary), mono 11.5. */
@Composable
fun Key(text: String, primary: Boolean = false, icon: String? = null, enabled: Boolean = true, danger: Boolean = false, why: String = "", needsVm: Boolean = true, onClick: () -> Unit) {
    val c = when { !enabled -> H.FAINT; danger -> H.RED; primary -> H.FG; else -> H.STEEL }
    Row(
        Modifier
            .heightIn(min = 40.dp)
            .semantics { selected = primary }
            .background(if (primary && enabled) H.ACCENT.copy(alpha = .16f) else H.PANEL_HI)
            .border(1.dp, if (primary && enabled) H.ACCENT else H.LINE)
            // a greyed key still answers a tap, with the reason, instead of feeling dead
            .clickable {
                if (enabled) onClick()
                else if (needsVm && !Link.up) Link.say("offline: reconnecting to the vm", bad = true)
                else Link.say(why.ifEmpty { "nothing to send yet" })
            }
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (icon != null) Ico(icon, 14.dp, c)
        T(text, c, 11.5.sp, maxLines = 1)
    }
}

/** A list row the size of a thumb. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun Row1(
    title: String,
    sub: String = "",
    icon: String? = null,
    iconColor: Color = H.MUTED,
    pip: Color? = null,
    trailing: String = "",
    trailingColor: Color = H.FAINT,
    selected: Boolean = false,
    onLong: (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .semantics { this.selected = selected }
            .background(if (selected) H.ACCENT.copy(alpha = .12f) else Color.Transparent)
            .then(if (onClick != null || onLong != null) Modifier.combinedClickable(onLongClick = onLong) { onClick?.invoke() } else Modifier)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (pip != null) Pip(pip)
        if (icon != null) Ico(icon, 18.dp, iconColor)
        Column(Modifier.weight(1f)) {
            T(title, H.FG, 13.5.sp)
            if (sub.isNotEmpty()) T(sub, H.FAINT, 11.sp)
        }
        if (trailing.isNotEmpty()) T(trailing, trailingColor, 11.sp)
    }
    Box(Modifier.fillMaxWidth().height(1.dp).background(H.LINE.copy(alpha = .6f)))
}

/** Text field in the Mac look: BG fill, LINE border, ACCENT cursor. */
@Composable
fun Field(
    value: String,
    onChange: (String) -> Unit,
    hint: String,
    modifier: Modifier = Modifier,
    singleLine: Boolean = true,
    minHeight: Dp = 40.dp,
) {
    BasicTextField(
        value, onChange, singleLine = singleLine,
        textStyle = TextStyle(color = H.FG, fontFamily = H.Mono, fontSize = 13.sp),
        cursorBrush = SolidColor(H.ACCENT),
        modifier = modifier,
        decorationBox = { inner ->
            Box(
                Modifier.fillMaxWidth().heightIn(min = minHeight).background(H.BG, RoundedCornerShape(6.dp))
                    .border(1.dp, H.LINE, RoundedCornerShape(6.dp)).padding(horizontal = 10.dp, vertical = 10.dp),
                contentAlignment = if (singleLine) Alignment.CenterStart else Alignment.TopStart,
            ) {
                if (value.isEmpty()) T(hint, H.FAINT, 13.sp)
                inner()
            }
        },
    )
}

/** Loading / empty / error / offline, said plainly in one place. */
@Composable
fun Note(text: String, color: Color = H.FAINT, icon: String? = null) {
    Row(Modifier.fillMaxWidth().padding(24.dp), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) { Ico(icon, 16.dp, color); Spacer(Modifier.width(8.dp)) }
        T(text, color, 12.5.sp, maxLines = 4)
    }
}

@Composable
fun Divider() = Box(Modifier.fillMaxWidth().height(1.dp).background(H.LINE))

/** "node index.js" out of "/usr/bin/node /x/index.js start --port 1"; kernel threads stay "[kworker/0:1]". */
fun procName(cmd: String): String {
    if (cmd.startsWith("[")) return cmd
    val t = cmd.trim().split(' ').filter { it.isNotEmpty() }
    val b = t.firstOrNull()?.substringAfterLast('/') ?: return cmd
    val interp = b in setOf("node", "python", "python3", "bash", "sh", "ruby", "perl", "deno", "bun") || b.startsWith("python3.")
    val arg = t.drop(1).firstOrNull { !it.startsWith("-") }?.substringAfterLast('/')
    return if (interp && arg != null) "$b $arg" else b
}

fun human(b: Long): String {
    val u = listOf("B", "K", "M", "G", "T")
    var v = b.toDouble(); var i = 0
    while (v >= 1024 && i < u.size - 1) { v /= 1024; i++ }
    return if (i == 0) "$b B" else String.format("%.1f %s", v, u[i])
}

fun ago(epochS: Long): String {
    if (epochS <= 0) return ""
    val d = System.currentTimeMillis() / 1000 - epochS
    return when {
        d < 60 -> "now"
        d < 3600 -> "${d / 60}m"
        d < 86400 -> "${d / 3600}h"
        else -> "${d / 86400}d"
    }
}

fun uptime(s: Long): String = when {
    s >= 86400 -> "${s / 86400}d ${(s % 86400) / 3600}h"
    s >= 3600 -> "${s / 3600}h ${(s % 3600) / 60}m"
    else -> "${s / 60}m"
}

val BorderLine = BorderStroke(1.dp, H.LINE)
