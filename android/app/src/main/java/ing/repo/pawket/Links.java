package ing.repo.pawket;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

final class Links {
    private static final Pattern LINK =
            Pattern.compile("https?://[^\\s<>\"“”]+", Pattern.CASE_INSENSITIVE);

    private Links() {}

    /** The first link in what someone pasted or another app shared, often a whole sentence. */
    static String find(CharSequence text) {
        Matcher found = LINK.matcher(text == null ? "" : text);
        if (!found.find()) {
            return "";
        }
        String link = found.group().replaceFirst("[.,;:!?)\\]}’']+$", "");
        return "https" + link.substring(link.indexOf(':'));
    }

    /** A title as a file name that every phone and computer accepts. */
    static String fileName(String title) {
        String name = title.replaceAll("[\\\\/:*?\"<>|\\p{Cntrl}]+", " ").replaceAll("\\s+", " ").trim();
        name = name.replaceFirst("^\\.+", "");
        int end = Math.min(name.length(), 80);
        if (end > 0 && end < name.length() && Character.isHighSurrogate(name.charAt(end - 1))) {
            end--;
        }
        name = name.substring(0, end).replaceFirst("[. ]+$", "");
        return name.isEmpty() ? "Pawket" : name;
    }
}
