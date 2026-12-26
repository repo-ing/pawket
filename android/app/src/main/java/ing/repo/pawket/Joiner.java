package ing.repo.pawket;

import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMuxer;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;

/** Writes loose tracks into one MP4 or M4A, without changing the picture or the sound. */
final class Joiner {
    private static final int ROOM = 4 * 1024 * 1024;

    interface Stop {
        boolean isWanted();
    }

    private static final class Track {
        final MediaExtractor from;
        final int out;

        Track(MediaExtractor from, int out) {
            this.from = from;
            this.out = out;
        }
    }

    private Joiner() {}

    static void join(List<File> files, boolean soundOnly, File target, Stop stop) throws IOException {
        List<MediaExtractor> open = new ArrayList<>();
        MediaMuxer muxer = new MediaMuxer(target.getPath(), MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
        try {
            List<Track> tracks = new ArrayList<>();
            boolean hasPicture = false;
            boolean hasSound = false;
            int room = ROOM;
            for (File file : files) {
                MediaExtractor from = new MediaExtractor();
                open.add(from);
                from.setDataSource(file.getPath());
                for (int index = 0; index < from.getTrackCount(); index++) {
                    MediaFormat format = from.getTrackFormat(index);
                    String type = String.valueOf(format.getString(MediaFormat.KEY_MIME));
                    boolean isPicture = type.startsWith("video/") && !hasPicture && !soundOnly;
                    boolean isSound = type.startsWith("audio/") && !hasSound;
                    if (!isPicture && !isSound) {
                        continue;
                    }
                    // One extractor per track, so that each is read at its own pace.
                    MediaExtractor own = new MediaExtractor();
                    open.add(own);
                    own.setDataSource(file.getPath());
                    own.selectTrack(index);
                    if (isPicture && format.containsKey(MediaFormat.KEY_ROTATION)) {
                        muxer.setOrientationHint(format.getInteger(MediaFormat.KEY_ROTATION));
                    }
                    if (format.containsKey(MediaFormat.KEY_MAX_INPUT_SIZE)) {
                        room = Math.max(room, format.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE));
                    }
                    tracks.add(new Track(own, muxer.addTrack(format)));
                    hasPicture |= isPicture;
                    hasSound |= isSound;
                }
            }
            if (tracks.isEmpty()) {
                throw new IOException("nothing to join");
            }
            muxer.start();
            copy(tracks, muxer, ByteBuffer.allocateDirect(room), stop);
            muxer.stop();
        } catch (IllegalStateException | IllegalArgumentException error) {
            throw new IOException(error);
        } finally {
            muxer.release();
            for (MediaExtractor from : open) {
                from.release();
            }
        }
    }

    /** Takes the earliest piece each time, so players can read the file straight through. */
    private static void copy(List<Track> tracks, MediaMuxer muxer, ByteBuffer buffer, Stop stop)
            throws IOException {
        // Streams often start late; every track moves back by the same amount.
        long start = Long.MAX_VALUE;
        for (Track track : tracks) {
            long time = track.from.getSampleTime();
            start = time < 0 ? start : Math.min(start, time);
        }
        MediaCodec.BufferInfo about = new MediaCodec.BufferInfo();
        while (!stop.isWanted()) {
            Track next = null;
            for (Track track : tracks) {
                long time = track.from.getSampleTime();
                if (time >= 0 && (next == null || time < next.from.getSampleTime())) {
                    next = track;
                }
            }
            if (next == null) {
                return;
            }
            buffer.clear();
            int size = next.from.readSampleData(buffer, 0);
            if (size < 0) {
                return;
            }
            boolean isKey = (next.from.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0;
            about.set(0, size, next.from.getSampleTime() - start, isKey ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
            muxer.writeSampleData(next.out, buffer, about);
            next.from.advance();
        }
    }
}
