package ing.repo.pawket;

import android.content.Context;
import android.content.SharedPreferences;
import android.util.Log;
import com.chaquo.python.PyObject;
import com.chaquo.python.Python;
import com.chaquo.python.android.AndroidPlatform;
import java.io.File;
import org.json.JSONException;
import org.json.JSONObject;

/** `pawket.py`, which runs yt-dlp. Always used from the one worker thread. */
final class Engine {
    private static final long DAY = 24 * 60 * 60 * 1000L;

    private final Context context;
    private PyObject module;

    Engine(Context context) {
        this.context = context;
    }

    /** Loads yt-dlp, and once a day looks for a newer one first, because sites keep changing. */
    void start() {
        if (module != null) {
            return;
        }
        if (!Python.isStarted()) {
            Python.start(new AndroidPlatform(context));
        }
        PyObject loaded = Python.getInstance().getModule("pawket");
        SharedPreferences kept = context.getSharedPreferences("engine", Context.MODE_PRIVATE);
        long now = System.currentTimeMillis();
        boolean isDue = Math.abs(now - kept.getLong("looked", 0)) > DAY;
        String folder = new File(context.getFilesDir(), "yt-dlp").getPath();
        try {
            JSONObject said = new JSONObject(loaded.callAttr("start", folder, isDue).toString());
            Log.i("Pawket", "yt-dlp " + said.getString("version"));
            if (said.getBoolean("looked")) {
                kept.edit().putLong("looked", now).apply();
            }
        } catch (JSONException error) {
            throw new IllegalStateException(error);
        }
        module = loaded;
    }

    JSONObject fetch(String link, boolean song, File folder, Watcher watcher) throws JSONException {
        start();
        String wanted = song ? "song" : "video";
        return new JSONObject(module.callAttr("fetch", link, wanted, folder.getPath(), watcher).toString());
    }
}
