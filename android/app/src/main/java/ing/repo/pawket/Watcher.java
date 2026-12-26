package ing.repo.pawket;

/** What `pawket.py` tells as it goes. It calls these by name. */
public interface Watcher {
    void title(String title);

    void percent(int percent);

    boolean stopped();
}
