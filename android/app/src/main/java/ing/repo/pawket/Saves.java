package ing.repo.pawket;

import android.content.Context;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The list of saves, newest first, worked through one at a time. */
final class Saves {
    private final Context context;
    private final Engine engine;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final List<Save> all = new ArrayList<>();
    private final List<Runnable> listeners = new ArrayList<>();
    /** The one on the screen. */
    Save shown;

    Saves(Context context) {
        this.context = context;
        this.engine = new Engine(context);
    }

    List<Save> all() {
        return all;
    }

    Save current() {
        for (int index = all.size() - 1; index >= 0; index--) {
            if (all.get(index).isBusy()) {
                return all.get(index);
            }
        }
        return null;
    }

    void listen(Runnable listener) {
        listeners.add(listener);
    }

    void unlisten(Runnable listener) {
        listeners.remove(listener);
    }

    private void changed() {
        for (Runnable listener : new ArrayList<>(listeners)) {
            listener.run();
        }
    }

    /** Gets the slow start over with while someone is still choosing. */
    void warmUp() {
        worker.execute(() -> {
            try {
                engine.start();
            } catch (RuntimeException error) {
                Log.w("Pawket", "could not start", error);
            }
        });
    }

    void add(String link, boolean song) {
        Save save = new Save(link, song);
        all.add(0, save);
        shown = save;
        SaveService.start(context);
        worker.execute(() -> run(save));
        changed();
    }

    void stop(Save save) {
        save.stopped = true;
        remove(save);
    }

    /** Off the list. One that is still being saved takes its place on the screen. */
    void remove(Save save) {
        all.remove(save);
        shown = current();
        changed();
    }

    void again(Save save) {
        all.remove(save);
        add(save.link, save.song);
    }

    /** The words for what `pawket.py` says went wrong. */
    private static int wordsFor(String problem) {
        switch (problem) {
            case "full":
                return R.string.full;
            case "nothing":
                return R.string.nothing;
            case "locked":
                return R.string.locked;
            case "offline":
                return R.string.offline;
            case "country":
                return R.string.country;
            case "account":
                return R.string.account;
            case "gone":
                return R.string.gone;
            case "whole_list":
                return R.string.whole_list;
            case "live":
                return R.string.live;
            default:
                return R.string.failed;
        }
    }

    private void run(Save save) {
        if (save.stopped) {
            return;
        }
        main.post(() -> {
            save.state = Save.State.FETCHING;
            changed();
        });
        File folder = new File(context.getCacheDir(), "saving");
        clear(folder);
        int problem = 0;
        try {
            if (!folder.mkdirs()) {
                throw new IOException("no folder");
            }
            JSONObject said = engine.fetch(save.link, save.song, folder, new Watcher() {
                @Override
                public void title(String title) {
                    main.post(() -> {
                        if (!title.isEmpty()) {
                            save.title = title;
                        }
                        changed();
                    });
                }

                @Override
                public void percent(int percent) {
                    main.post(() -> {
                        save.percent = percent;
                        changed();
                    });
                }

                @Override
                public boolean stopped() {
                    return save.stopped;
                }
            });
            if (said.has("error")) {
                problem = wordsFor(said.getString("error"));
            } else if (!said.has("stopped")) {
                keep(save, said, folder);
            }
        } catch (IOException | JSONException | RuntimeException error) {
            Log.w("Pawket", "could not save", error);
            problem = String.valueOf(error.getMessage()).contains("ENOSPC")
                    ? R.string.full : R.string.failed;
        } finally {
            clear(folder);
        }
        if (problem != 0) {
            int words = problem;
            main.post(() -> {
                save.state = Save.State.FAILED;
                save.problem = words;
                changed();
            });
        }
    }

    private void keep(Save save, JSONObject said, File folder) throws IOException, JSONException {
        List<File> files = new ArrayList<>();
        JSONArray names = said.getJSONArray("files");
        for (int index = 0; index < names.length(); index++) {
            files.add(new File(names.getString(index)));
        }
        boolean song = said.getBoolean("song");
        File ready = files.get(0);
        if (said.getBoolean("join")) {
            File joined = new File(folder, song ? "ready.m4a" : "ready.mp4");
            try {
                Joiner.join(files, song, joined, () -> save.stopped);
                ready = joined;
            } catch (IOException error) {
                // A file that is already whole is still worth keeping as it came.
                if (files.size() > 1) {
                    throw error;
                }
                Log.w("Pawket", "kept as it came", error);
            }
        }
        if (save.stopped) {
            return;
        }
        Uri place = Library.add(context, ready, said.getString("title"), said.getString("artist"), song);
        String type = Library.typeOf(ready, song);
        main.post(() -> {
            save.state = Save.State.SAVED;
            save.file = place;
            save.type = type;
            changed();
        });
    }

    private static void clear(File folder) {
        File[] files = folder.listFiles();
        for (File file : files == null ? new File[0] : files) {
            file.delete();
        }
        folder.delete();
    }
}
