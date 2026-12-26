package ing.repo.pawket;

import android.app.Application;

/** Holds the saves, so they outlive the screen that started them. */
public final class App extends Application {
    Saves saves;

    @Override
    public void onCreate() {
        super.onCreate();
        saves = new Saves(this);
    }
}
