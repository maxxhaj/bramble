package dev.bramble.app

import android.Manifest
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.RemoteInput
import org.json.JSONArray
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

/**
 * Phone push (v30): UnifiedPush endpoint -> `SetPush` on the server; the
 * server Web-Push-encrypts inbox items (the connector decrypts them); each
 * notification carries the agent's menu options as buttons plus a reply
 * field, answered with `InboxReply` without opening the app.
 */
object Push {
    private const val P = "push"
    const val CH_WAIT = "needs-you"
    const val CH_INFO = "activity"

    fun prefs(ctx: Context) = ctx.getSharedPreferences(P, Context.MODE_PRIVATE)

    /** Settings toggle: pick the distributor (ntfy app, ...) and register. */
    fun enable(act: Activity, done: (String) -> Unit) {
        if (Build.VERSION.SDK_INT >= 33 && act.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED)
            act.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7)
        if (UnifiedPush.getDistributors(act).isEmpty()) {
            done("install a UnifiedPush distributor first (the ntfy app works)"); return
        }
        UnifiedPush.tryUseCurrentOrDefaultDistributor(act) { ok ->
            if (ok) { prefs(act).edit().putBoolean("on", true).apply(); UnifiedPush.register(act); done("registering with ${UnifiedPush.getAckDistributor(act) ?: "distributor"}…") }
            else done("no distributor picked")
        }
    }

    fun disable(ctx: Context) {
        prefs(ctx).edit().putBoolean("on", false).remove("endpoint").apply()
        UnifiedPush.unregister(ctx)
        if (Link.up) Link.msg("SetPush", config(ctx).put("endpoint", ""))
    }

    fun on(ctx: Context) = prefs(ctx).getBoolean("on", false)

    /** The PushConfig the server stores for this device. */
    fun config(ctx: Context): JSONObject {
        val p = prefs(ctx)
        val kinds = JSONArray().put("NeedsYou").put("Limit").put("Failed")
        if (p.getBoolean("done", false)) kinds.put("Done")
        val tz = java.util.TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60000
        return JSONObject()
            .put("endpoint", p.getString("endpoint", "") ?: "")
            .put("p256dh", p.getString("p256dh", "") ?: "")
            .put("auth", p.getString("auth", "") ?: "")
            .put("kinds", kinds)
            .put("quiet_from", p.getInt("quiet_from", 0))
            .put("quiet_to", p.getInt("quiet_to", 0))
            .put("tz_min", tz)
    }

    /** After Welcome (server v30+): make sure the server has our endpoint. */
    fun sync(ctx: Context) {
        if (Link.serverVersion < 30 || !on(ctx)) return
        if ((prefs(ctx).getString("endpoint", "") ?: "").isEmpty()) return
        Link.msg("SetPush", config(ctx))
    }

    fun channels(ctx: Context) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CH_WAIT, "agent needs you", NotificationManager.IMPORTANCE_HIGH))
        nm.createNotificationChannel(NotificationChannel(CH_INFO, "agent activity", NotificationManager.IMPORTANCE_DEFAULT))
    }

    /** Show one InboxItem as a notification with quick replies. */
    fun show(ctx: Context, it: JSONObject) {
        channels(ctx)
        val id = it.optLong("id")
        val kind = it.str("kind")
        val nid = (id % Int.MAX_VALUE).toInt()
        val open = PendingIntent.getActivity(ctx, nid, Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP).putExtra("inbox", id),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val tail = it.str("body").lines().filter { l -> l.isNotBlank() }.takeLast(6).joinToString("\n")
        val b = NotificationCompat.Builder(ctx, if (kind == "NeedsYou") CH_WAIT else CH_INFO)
            .setSmallIcon(R.drawable.ic_direwolf)
            .setContentTitle(it.str("title").ifEmpty { kind })
            .setContentText(tail.lines().lastOrNull() ?: "")
            .setStyle(NotificationCompat.BigTextStyle().bigText(tail))
            .setContentIntent(open)
            .setAutoCancel(true)
            .setCategory(if (kind == "NeedsYou") NotificationCompat.CATEGORY_MESSAGE else NotificationCompat.CATEGORY_STATUS)
        if (kind == "NeedsYou") {
            val opts = it.optJSONArray("options")
            for (i in 0 until minOf(opts?.length() ?: 0, 2)) {
                val o = opts!!.getString(i)
                val digit = o.substringBefore('.').trim()
                val label = o.substringAfter('.').trim().take(24).ifEmpty { o }
                b.addAction(0, label, reply(ctx, id, nid, digit, i))
            }
            val ri = RemoteInput.Builder(ReplyReceiver.KEY).setLabel("reply to the agent").build()
            b.addAction(NotificationCompat.Action.Builder(0, "reply", reply(ctx, id, nid, null, 9)).addRemoteInput(ri).build())
        }
        runCatching { NotificationManagerCompat.from(ctx).notify(nid, b.build()) }
    }

    private fun reply(ctx: Context, id: Long, nid: Int, text: String?, slot: Int): PendingIntent {
        val i = Intent(ctx, ReplyReceiver::class.java).putExtra("id", id).putExtra("nid", nid)
        if (text != null) i.putExtra("text", text)
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (text == null) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE)
        return PendingIntent.getBroadcast(ctx, nid * 10 + slot, i, flags)
    }
}

class PushServiceImpl : PushService() {
    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) {
        val k = endpoint.pubKeySet
        Push.prefs(this).edit().putString("endpoint", endpoint.url)
            .putString("p256dh", k?.pubKey ?: "").putString("auth", k?.auth ?: "").apply()
        Handler(Looper.getMainLooper()).post {
            if (Link.up) { Push.sync(this); Link.say("push on") }
        }
    }

    override fun onMessage(message: PushMessage, instance: String) {
        val o = runCatching { JSONObject(String(message.content)) }.getOrNull() ?: return
        Push.show(this, o)
    }

    override fun onRegistrationFailed(reason: FailedReason, instance: String) {
        Push.prefs(this).edit().putBoolean("on", false).apply()
        Handler(Looper.getMainLooper()).post { Link.say("push registration failed: $reason", bad = true) }
    }

    override fun onUnregistered(instance: String) {
        Push.prefs(this).edit().remove("endpoint").putBoolean("on", false).apply()
    }
}

/** Notification button / inline reply -> InboxReply over a (re)opened link. */
class ReplyReceiver : BroadcastReceiver() {
    companion object { const val KEY = "reply" }

    override fun onReceive(ctx: Context, intent: Intent) {
        val id = intent.getLongExtra("id", 0)
        val nid = intent.getIntExtra("nid", 0)
        val text = intent.getStringExtra("text") ?: RemoteInput.getResultsFromIntent(intent)?.getCharSequence(KEY)?.toString() ?: return
        val pending = goAsync()
        val main = Handler(Looper.getMainLooper())
        main.post {
            Link.whenUp(ctx) {
                Link.msg("InboxReply", JSONObject().put("id", id).put("text", text))
                NotificationManagerCompat.from(ctx).cancel(nid)
                pending.finish()
            }
            // give up quietly after 9 s (receivers get ~10)
            main.postDelayed({ runCatching { pending.finish() } }, 9000)
        }
    }
}
