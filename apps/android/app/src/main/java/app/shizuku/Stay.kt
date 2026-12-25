package app.shizuku

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder

/**
 * Keeps the app alive behind others while AIs elsewhere may use it, and says so all the time.
 * It ends with the app's window, which the pages live in.
 */
class Stay : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val shown = Notification.Builder(this, channel(this, STAY, "外からの操作", NotificationManager.IMPORTANCE_LOW))
            .setSmallIcon(R.drawable.icon).setContentTitle("AIからの操作を受け付けています").setContentText("押すと開きます。止めるには「PCや外のAIとつなぐ」でオフにします")
            .setContentIntent(open(this)).setOngoing(true).build()
        if (android.os.Build.VERSION.SDK_INT >= 34) startForeground(1, shown, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE) else startForeground(1, shown)
        return START_NOT_STICKY
    }

    companion object {
        private const val STAY = "stay"
        private const val ASK = "ask"

        private fun channel(context: Context, id: String, name: String, weight: Int): String {
            context.getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel(id, name, weight))
            return id
        }
        private fun open(context: Context) = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE,
        )

        /** What went wrong, if anything: Android only allows it while the app is in front. */
        fun set(context: Context, on: Boolean): String? = runCatching {
            val service = Intent(context, Stay::class.java)
            if (on) context.startForegroundService(service) else context.stopService(service)
        }.exceptionOrNull()?.let { "裏で動き続けられません: ${it.message}" }

        /** Calls the user back to a question that waits in the app. */
        fun call(context: Context, title: String) {
            context.getSystemService(NotificationManager::class.java).notify(
                2, Notification.Builder(context, channel(context, ASK, "AIからの確認", NotificationManager.IMPORTANCE_HIGH))
                    .setSmallIcon(R.drawable.icon).setContentTitle("確認が必要です").setContentText(title)
                    .setContentIntent(open(context)).setAutoCancel(true).build(),
            )
        }
        fun quiet(context: Context) = context.getSystemService(NotificationManager::class.java).cancel(2)
    }
}
