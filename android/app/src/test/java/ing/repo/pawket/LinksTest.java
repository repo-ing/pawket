package ing.repo.pawket;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

public final class LinksTest {
    @Test
    public void theLinkIsFoundInWhatAnAppShares() {
        assertEquals("https://youtu.be/a", Links.find("https://youtu.be/a"));
        assertEquals("https://x.com/a/status/1?s=20", Links.find("Look! https://x.com/a/status/1?s=20."));
        assertEquals("https://a.com/b", Links.find("Song (http://a.com/b) by C"));
        assertEquals("https://a.com/b", Links.find("HTTP://a.com/b"));
        assertEquals("", Links.find("no link here"));
        assertEquals("", Links.find(null));
    }

    @Test
    public void titlesBecomeFileNames() {
        assertEquals("AC DC Live", Links.fileName("AC/DC: Live?"));
        assertEquals("hidden", Links.fileName("..hidden. "));
        assertEquals("Pawket", Links.fileName("???"));
        assertEquals("Ünïcode 猫", Links.fileName("Ünïcode 猫"));
        assertEquals(80, Links.fileName("a".repeat(200)).length());
        assertEquals("a".repeat(79), Links.fileName("a".repeat(79) + "😺 and more"));
    }
}
