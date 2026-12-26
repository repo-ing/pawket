package ing.repo.pawket;

import android.net.Uri;

/** One link being saved. Only the main thread changes it, except `stopped`. */
final class Save {
    enum State { WAITING, FETCHING, SAVED, FAILED }

    final String link;
    final boolean song;
    String title;
    State state = State.WAITING;
    int percent;
    /** Where it is, once saved. */
    Uri file;
    String type;
    /** What went wrong, in plain words. */
    String problem;
    volatile boolean stopped;

    Save(String link, boolean song) {
        this.link = link;
        this.song = song;
        this.title = link.replaceFirst("^https://(www\\.)?", "");
    }

    boolean isBusy() {
        return state == State.WAITING || state == State.FETCHING;
    }
}
