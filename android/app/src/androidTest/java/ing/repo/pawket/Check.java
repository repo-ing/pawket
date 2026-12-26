package ing.repo.pawket;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/**
 * Uses the app on a real device the way a person does: shares links to it,
 * presses the buttons, waits, and opens what landed in the library. It then
 * takes its files out again. Links come with `-e video … -e song …`.
 */
public final class Check extends Instrumentation {
    private static final String CLIP = "https://www.w3schools.com/html/mov_bbb.mp4";
    private Bundle given;
    private final Bundle said = new Bundle();

    @Override
    public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        given = arguments;
        start();
    }

    @Override
    public void onStart() {
        boolean passed = true;
        try {
            said.putString("video", save(given.getString("video", CLIP), false));
            said.putString("song", save(given.getString("song", CLIP), true));
            said.putString("bad link", refused("https://192.168.1.1/a.mp4"));
        } catch (Throwable error) {
            passed = false;
            said.putString("failed", android.util.Log.getStackTraceString(error));
        }
        said.putString("result", passed ? "PASSED" : "FAILED");
        finish(passed ? Activity.RESULT_OK : Activity.RESULT_CANCELED, said);
    }

    private Save share(String link, boolean song) {
        Context context = getTargetContext();
        Intent share = new Intent(Intent.ACTION_SEND)
                .setClass(context, MainActivity.class)
                .setType("text/plain")
                .putExtra(Intent.EXTRA_TEXT, "Look at this: " + link)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        Activity screen = startActivitySync(share);
        waitForIdleSync();
        expect(screen.findViewById(R.id.choices).getVisibility() == View.VISIBLE, "the two buttons show");
        runOnMainSync(() -> screen.findViewById(song ? R.id.song : R.id.video).performClick());
        Saves saves = ((App) context.getApplicationContext()).saves;
        Save save = saves.all().get(0);
        long end = SystemClock.uptimeMillis() + 180_000;
        while (save.isBusy() && SystemClock.uptimeMillis() < end) {
            SystemClock.sleep(200);
        }
        waitForIdleSync();
        runOnMainSync(() -> {
            View row = screen.findViewById(R.id.saves);
            said.putString("row", ((TextView) row.findViewById(R.id.state)).getText() + " ["
                    + ((Button) row.findViewById(R.id.act)).getText() + "]");
        });
        return save;
    }

    private String save(String link, boolean song) throws Exception {
        long before = SystemClock.uptimeMillis();
        Save save = share(link, song);
        long took = SystemClock.uptimeMillis() - before;
        expect(save.state == Save.State.SAVED, "saved, not: " + save.problem);
        Context context = getTargetContext();
        MediaExtractor file = new MediaExtractor();
        List<String> tracks = new ArrayList<>();
        long length = 0;
        try {
            file.setDataSource(context, save.file, null);
            for (int index = 0; index < file.getTrackCount(); index++) {
                MediaFormat track = file.getTrackFormat(index);
                tracks.add(track.getString(MediaFormat.KEY_MIME));
                length = Math.max(length, track.getLong(MediaFormat.KEY_DURATION) / 1000);
            }
        } finally {
            file.release();
            context.getContentResolver().delete(save.file, null, null);
        }
        expect(tracks.contains("audio/mp4a-latm"), "sound in " + tracks);
        expect(tracks.contains("video/avc") != song, "the right tracks in " + tracks);
        expect(length > 5_000, "all of it, not " + length + " ms");
        return save.title + ": " + tracks + ", " + length + " ms long, in " + took + " ms, " + said.getString("row");
    }

    private String refused(String link) {
        Save save = share(link, false);
        expect(save.state == Save.State.FAILED, "a private address is refused");
        return said.getString("row");
    }

    private static void expect(boolean isTrue, String what) {
        if (!isTrue) {
            throw new AssertionError(what);
        }
    }
}
