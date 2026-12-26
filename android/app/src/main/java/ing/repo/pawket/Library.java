package ing.repo.pawket;

import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.net.Uri;
import android.os.Environment;
import android.os.FileUtils;
import android.provider.MediaStore;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.Locale;

/** Puts a finished file where the phone's gallery and music apps look. */
final class Library {
    private Library() {}

    /** The ending without its dot. A song in an MP4 is an M4A. */
    private static String endingOf(File file, boolean song) {
        String name = file.getName();
        String ending = name.substring(name.lastIndexOf('.') + 1).toLowerCase(Locale.ROOT);
        return song && ending.equals("mp4") ? "m4a" : ending;
    }

    static String typeOf(File file, boolean song) {
        String ending = endingOf(file, song);
        String kind = song ? "audio/" : "video/";
        String known = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending);
        if (known != null && known.startsWith(kind)) {
            return known;
        }
        return kind + (ending.equals("webm") ? "webm" : "mp4");
    }

    static Uri add(Context context, File file, String title, String artist, boolean song) throws IOException {
        ContentResolver library = context.getContentResolver();
        ContentValues about = new ContentValues();
        about.put(MediaStore.MediaColumns.DISPLAY_NAME, Links.fileName(title) + "." + endingOf(file, song));
        about.put(MediaStore.MediaColumns.MIME_TYPE, typeOf(file, song));
        about.put(MediaStore.MediaColumns.TITLE, title);
        about.put(MediaStore.MediaColumns.RELATIVE_PATH,
                (song ? Environment.DIRECTORY_MUSIC : Environment.DIRECTORY_MOVIES) + "/Pawket");
        about.put(MediaStore.MediaColumns.IS_PENDING, 1);
        if (song) {
            about.put(MediaStore.Audio.AudioColumns.IS_MUSIC, 1);
            if (!artist.isEmpty()) {
                about.put(MediaStore.Audio.AudioColumns.ARTIST, artist);
            }
        }
        String volume = MediaStore.VOLUME_EXTERNAL_PRIMARY;
        Uri place = library.insert(song
                ? MediaStore.Audio.Media.getContentUri(volume)
                : MediaStore.Video.Media.getContentUri(volume), about);
        if (place == null) {
            throw new IOException("the library said no");
        }
        try (InputStream in = new FileInputStream(file); OutputStream out = library.openOutputStream(place)) {
            if (out == null) {
                throw new IOException("the library said no");
            }
            FileUtils.copy(in, out);
        } catch (IOException | RuntimeException error) {
            library.delete(place, null, null);
            throw error;
        }
        ContentValues ready = new ContentValues();
        ready.put(MediaStore.MediaColumns.IS_PENDING, 0);
        library.update(place, ready, null, null);
        return place;
    }
}
