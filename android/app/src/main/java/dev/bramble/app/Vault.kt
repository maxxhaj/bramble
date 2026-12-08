package dev.bramble.app

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.PersistableBundle
import android.view.WindowManager
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Alignment
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import org.json.JSONObject

/**
 * v36 vault: Minhaj's API keys, tokens and notes (sops files on the VM).
 * Key names are listed; a value is fetched only on reveal/copy, kept in memory
 * while this screen is open, hidden again after 20 s, and wiped when you leave.
 * The window is FLAG_SECURE here, so no screenshots or recents preview.
 */
@Composable
fun VaultScreen() {
    val ctx = LocalContext.current
    DisposableEffect(Unit) {
        val w = (ctx as? Activity)?.window
        w?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        if (Link.up && Link.serverVersion >= 36) Link.unit("VaultList")
        onDispose {
            w?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
            Link.vaultValues.clear()
        }
    }
    var q by remember { mutableStateOf("") }
    var open by remember { mutableStateOf("") }
    var adding by remember { mutableStateOf(false) }
    Page {
        if (Link.serverVersion in 1..35) { Note("this vm runs an older bramble; update it for the vault", icon = "circle-alert"); return@Page }
        Field(q, { q = it }, "search keys and projects", Modifier.fillMaxWidth().padding(horizontal = 14.dp))
        val mods = Link.vault.filter { m ->
            q.isBlank() || m.str("name").contains(q, true) || keys(m).any { it.contains(q, true) }
        }
        if (Link.vault.isEmpty()) Note("vault is empty or still loading", icon = "lock")
        for (group in mods.map { it.str("group") }.distinct()) {
            Panel(title = group) {
                for (m in mods.filter { it.str("group") == group }) {
                    val name = m.str("name")
                    val ks = keys(m)
                    Row1(name, sub = "${ks.size} keys", icon = "lock", selected = open == name) { open = if (open == name) "" else name }
                    if (open == name || (q.isNotBlank() && ks.any { it.contains(q, true) })) {
                        for (k in ks.filter { q.isBlank() || name.contains(q, true) || it.contains(q, true) }) KeyRow(ctx, name, k)
                    }
                }
            }
        }
        Panel(title = "add a key") {
            if (!adding) Key("add", icon = "plus") { adding = true } else AddKey(open) { adding = false }
        }
    }
}

private fun keys(m: JSONObject): List<String> = m.optJSONArray("keys")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()

@Composable
private fun KeyRow(ctx: Context, module: String, key: String) {
    val id = "$module/$key"
    val value = Link.vaultValues[id]
    var shown by remember { mutableStateOf(false) }
    var copyWanted by remember { mutableStateOf(false) }
    var confirm by remember { mutableStateOf(false) }
    LaunchedEffect(shown, value) { if (shown && value != null) { delay(20_000); shown = false } }
    LaunchedEffect(copyWanted, value) {
        if (copyWanted && value != null) { copy(ctx, key, value); copyWanted = false }
    }
    Row1(key, sub = if (shown && value != null) value else "••••••••", icon = "braces")
    Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        Key(if (shown) "hide" else "reveal", icon = "eye") { if (!shown && value == null) Link.vaultGet(module, key); shown = !shown }
        Key("copy", icon = "copy") { if (value == null) Link.vaultGet(module, key); copyWanted = true }
        Key(if (confirm) "really delete?" else "delete", icon = "trash", danger = true) {
            if (confirm) { Link.vaultDelete(module, key); Link.vaultValues.remove(id) } else confirm = true
        }
    }
}

@Composable
private fun AddKey(module0: String, done: () -> Unit) {
    var module by remember { mutableStateOf(module0) }
    var key by remember { mutableStateOf("") }
    var value by remember { mutableStateOf("") }
    Field(module, { module = it.trim() }, "project or tool (new ones go to local)", Modifier.fillMaxWidth())
    Field(key, { key = it.trim() }, "KEY_NAME", Modifier.fillMaxWidth())
    SecretField(value, { value = it })
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Key("save", primary = true, icon = "check", enabled = module.isNotEmpty() && key.isNotEmpty() && value.isNotEmpty()) {
            Link.vaultSet(module, key, value); value = ""; done()
        }
        Key("cancel") { value = ""; done() }
    }
}

/** Password-style input: dots, no suggestions, no keyboard learning. */
@Composable
private fun SecretField(value: String, onChange: (String) -> Unit) {
    androidx.compose.foundation.text.BasicTextField(
        value, onChange, singleLine = true,
        visualTransformation = androidx.compose.ui.text.input.PasswordVisualTransformation(),
        keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(
            keyboardType = androidx.compose.ui.text.input.KeyboardType.Password, autoCorrectEnabled = false,
        ),
        textStyle = androidx.compose.ui.text.TextStyle(color = H.FG, fontFamily = H.Mono, fontSize = 13.sp),
        cursorBrush = androidx.compose.ui.graphics.SolidColor(H.ACCENT),
        modifier = Modifier.fillMaxWidth(),
        decorationBox = { inner ->
            androidx.compose.foundation.layout.Box(
                Modifier.fillMaxWidth().background(H.BG, RoundedCornerShape(6.dp))
                    .border(1.dp, H.LINE, RoundedCornerShape(6.dp)).padding(horizontal = 10.dp, vertical = 10.dp),
            ) { if (value.isEmpty()) T("value (hidden)", H.FAINT, 13.sp); inner() }
        },
    )
}

/** Copy marked sensitive (no clipboard preview), cleared after 30 s. */
private fun copy(ctx: Context, label: String, value: String) {
    val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    val clip = ClipData.newPlainText(label, value)
    if (Build.VERSION.SDK_INT >= 33) clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    cm.setPrimaryClip(clip)
    Link.say("copied $label · clears in 30 s")
    android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
        runCatching {
            if (cm.primaryClip?.description?.label == label) {
                if (Build.VERSION.SDK_INT >= 28) cm.clearPrimaryClip() else cm.setPrimaryClip(ClipData.newPlainText("", ""))
            }
        }
    }, 30_000)
}
