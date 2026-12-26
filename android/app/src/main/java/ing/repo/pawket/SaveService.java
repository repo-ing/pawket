package ing.repo.pawket;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.IBinder;

/** Keeps a save going while the phone is locked or another app is open. */
public final class SaveService extends Service {
    private static final String CHANNEL = "saving";
    private static final int ID = 1;

    private final Runnable listener = this::show;
    private Saves saves;
    private String shown = "";

    static void start(Context context) {
        context.startForegroundService(new Intent(context, SaveService.class));
    }

    @Override
    public void onCreate() {
        super.onCreate();
        saves = ((App) getApplication()).saves;
        NotificationChannel channel =
                new NotificationChannel(CHANNEL, getString(R.string.saving), NotificationManager.IMPORTANCE_LOW);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        saves.listen(listener);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        startForeground(ID, notice(saves.current()), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        show();
        return START_NOT_STICKY;
    }

    private void show() {
        Save save = saves.current();
        if (save == null) {
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelf();
            return;
        }
        String now = save.title + save.percent;
        if (!now.equals(shown)) {
            shown = now;
            getSystemService(NotificationManager.class).notify(ID, notice(save));
        }
    }

    private Notification notice(Save save) {
        Intent open = new Intent(this, MainActivity.class);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.notice)
                .setContentTitle(getString(R.string.saving))
                .setContentText(save == null ? "" : save.title)
                .setProgress(100, save == null ? 0 : save.percent, save == null || save.percent == 0)
                .setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE))
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .build();
    }

    @Override
    public void onDestroy() {
        saves.unlisten(listener);
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
