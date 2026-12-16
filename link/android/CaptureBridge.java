package icu.demacia1314.codex;

import android.Manifest;
import android.app.Activity;
import android.content.ClipData;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Matrix;
import android.media.ExifInterface;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaPlayer;
import android.media.MediaRecorder;
import android.media.ThumbnailUtils;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.MediaStore;
import android.provider.OpenableColumns;

import org.json.JSONArray;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

// Android owns the system pickers, file descriptors and audio devices. Only
// the Rust composer may transfer ownership of a completed file to an upload.
public final class CaptureBridge {
    private static final int EVENT = 64, CAMERA = 718, DOCUMENT = 719, MICROPHONE = 720;
    private static final long MAX = 48L << 20;
    private static final int GRANTS = Intent.FLAG_GRANT_READ_URI_PERMISSION
        | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
    private static final String AUTHORITY = "icu.demacia1314.codex.capture";
    // A killed process can leave a partially written private file. Never
    // re-use it as a draft or let a second Activity delete a live upload.
    private static final AtomicBoolean CLEANED = new AtomicBoolean();
    private final Activity app;
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final ConcurrentLinkedQueue<String> replies = new ConcurrentLinkedQueue<>();
    private volatile Job active;
    private Job permission, picker;
    private MediaPlayer player;
    private long playing;
    private boolean foreground, destroyed, localCore;

    private static final class Job {
        final long id;
        final String kind;
        volatile boolean finish;
        volatile boolean recording;
        File output;
        Uri grant;
        Job(long id, String kind) { this.id = id; this.kind = kind; }
    }

    CaptureBridge(Activity app) { this.app = app; }

    private File directory() { return new File(app.getCacheDir(), "link-attachments"); }

    private File create(String suffix) throws IOException {
        File dir = directory();
        if (!dir.isDirectory() && !dir.mkdirs()) throw new IOException();
        File file = new File(dir, "link-" + UUID.randomUUID() + suffix);
        if (!file.createNewFile()) throw new IOException();
        return file;
    }

    private void reply(long id, String state, Object... details) {
        if (destroyed) return;
        JSONArray event = new JSONArray().put(id).put(state);
        for (Object item : details) event.put(item);
        if (id >= (1L << 48) && "ready".equals(state) && app instanceof CoreHost) {
            ((CoreHost)app).registerMedia(event);
        }
        replies.add(event.toString());
        LinkActivity.signal(EVENT);
    }

    String poll() { return replies.poll(); }

    // The UI may be suspended at the instant Core exits. Stop any live
    // capture here, without waiting for a future frame or button release.
    // Completed private files remain owned by their draft.
    void localCore(boolean open) {
        localCore=open;
        if(open || destroyed)return;
        if(playing >= (1L << 48))stopPlayback(true);
        Job job=active;
        if(job!=null && job.id >= (1L << 48)){
            cancel(job);
            reply(job.id,"cancel");
        }
    }

    void command(JSONArray request) {
        if (destroyed) return;
        String op = request.optString(0);
        long id = request.optLong(1);
        Job job = active;
        if ("cancel".equals(op)) {
            if (id == playing) stopPlayback(false);
            if (job != null && job.id == id) cancel(job);
            return;
        }
        if ("finish".equals(op)) {
            if (job != null && job.id == id) job.finish = true;
            return;
        }
        if ("stop".equals(op)) {
            if (id == playing) stopPlayback(true);
            return;
        }
        // Local capture generations start at 2^48. A late queued press must
        // not start recording after its session has already ended.
        if (!localCore && id >= (1L << 48) && id < (1L << 61)) {
            reply(id, "cancel");
            return;
        }
        if ("play".equals(op)) {
            play(id, new File(request.optString(2)));
            return;
        }
        if (!foreground || active != null || picker != null || permission != null) {
            reply(id, "error", "busy");
            return;
        }
        active = job = new Job(id, op);
        try {
            if ("voice".equals(op)) {
                if (app.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                        != PackageManager.PERMISSION_GRANTED) {
                    permission = job;
                    app.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, MICROPHONE);
                } else {
                    record(job);
                }
            } else {
                Intent intent;
                if ("file".equals(op)) {
                    intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
                } else {
                    if (!app.getPackageManager().hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
                        throw new IOException("No camera");
                    }
                    boolean video = "video".equals(op);
                    intent = new Intent(video ? MediaStore.ACTION_VIDEO_CAPTURE
                        : MediaStore.ACTION_IMAGE_CAPTURE);
                    job.output = create(video ? ".mp4" : ".jpg");
                    job.grant = Uri.parse("content://" + AUTHORITY + "/" + job.output.getName());
                    Output.granted = job.grant;
                    intent.putExtra(MediaStore.EXTRA_OUTPUT, job.grant).addFlags(GRANTS);
                    intent.setClipData(ClipData.newRawUri("capture", job.grant));
                    if (video) intent.putExtra(MediaStore.EXTRA_VIDEO_QUALITY, 1)
                        .putExtra(MediaStore.EXTRA_SIZE_LIMIT, MAX);
                }
                picker = job;
                app.startActivityForResult(intent, job.grant == null ? DOCUMENT : CAMERA);
            }
        } catch (IOException | RuntimeException e) {
            permission = picker = null;
            cancel(job);
            reply(id, "error", "unavailable");
        }
    }

    private void revoke(Job job) {
        if (job.grant == null) return;
        if (job.grant.equals(Output.granted)) Output.granted = null;
        try { app.revokeUriPermission(job.grant, GRANTS); }
        catch (RuntimeException ignored) {}
    }

    private void cancel(Job job) {
        if (active == job) active = null;
        revoke(job);
        if (job.output != null) job.output.delete();
    }

    boolean result(int code, int result, Intent data) {
        if (code != CAMERA && code != DOCUMENT) return false;
        Job job = picker;
        picker = null;
        if (job == null || job != active) return true;
        revoke(job);
        if (result != Activity.RESULT_OK) {
            cancel(job);
            reply(job.id, "cancel");
            return true;
        }
        Uri uri = data == null ? null : data.getData();
        io.execute(() -> importOriginal(job, uri));
        return true;
    }

    private static String safeName(String input) {
        String name = input == null ? "" : input.replaceAll("[\\p{Cntrl}<>:\"/\\\\|?*]", "_")
            .replaceAll("[. ]+$", "").trim();
        if (name.isEmpty()) name = "attachment";
        if (name.getBytes(StandardCharsets.UTF_8).length <= 255) return name;
        int dot = name.lastIndexOf('.');
        return "attachment" + ((dot >= 0 && name.length() - dot <= 24) ? name.substring(dot) : "");
    }

    private static final class TooLarge extends IOException {}

    private static String safeMediaSuffix(String name, String type) {
        String lower = name == null ? "" : name.toLowerCase(java.util.Locale.ROOT);
        for (String ext : new String[]{".wav",".mp3",".m4a",".ogg",".flac",".webm",".mp4",".mov",".mkv",".avi"}) {
            if (lower.endsWith(ext)) return ext;
        }
        String mime = type == null ? "" : type.toLowerCase(java.util.Locale.ROOT);
        if (mime.equals("audio/wav") || mime.equals("audio/x-wav")) return ".wav";
        if (mime.equals("audio/mpeg") || mime.equals("audio/mp3")) return ".mp3";
        if (mime.equals("audio/mp4") || mime.equals("audio/m4a") || mime.equals("audio/x-m4a")) return ".m4a";
        if (mime.equals("audio/ogg")) return ".ogg";
        if (mime.equals("audio/flac")) return ".flac";
        if (mime.equals("audio/webm")) return ".webm";
        if (mime.equals("video/mp4")) return ".mp4";
        if (mime.equals("video/quicktime")) return ".mov";
        if (mime.equals("video/webm")) return ".webm";
        if (mime.equals("video/x-matroska")) return ".mkv";
        if (mime.equals("video/x-msvideo")) return ".avi";
        return ".bin";
    }

    private void importOriginal(Job job, Uri uri) {
        File copy = null;
        try {
            boolean camera = job.output != null && job.output.length() > 0;
            String name, type;
            if (camera) {
                boolean video = "video".equals(job.kind);
                name = (video ? "video-" : "photo-") + System.currentTimeMillis() +
                    (video ? ".mp4" : ".jpg");
                type = video ? "video/mp4" : "image/jpeg";
                if (job.output.length() > MAX) throw new TooLarge();
            } else {
                if (uri == null || !"content".equals(uri.getScheme())
                        || AUTHORITY.equals(uri.getAuthority())) throw new IOException();
                type = app.getContentResolver().getType(uri);
                name = null;
                try (Cursor c = app.getContentResolver().query(uri, new String[]{
                        OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, null, null, null)) {
                    if (c != null && c.moveToFirst()) {
                        int size = c.getColumnIndex(OpenableColumns.SIZE);
                        int title = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                        if (size >= 0 && !c.isNull(size) && c.getLong(size) > MAX) throw new TooLarge();
                        if (title >= 0) name = c.getString(title);
                    }
                }
            }
            // Even camera results are copied to a fresh private inode. A late
            // write on a camera's retained descriptor cannot modify the upload.
            // Preserve known audio/video extensions so Core's localAudio format
            // detection and native video upload work for picked media files.
            copy = create(safeMediaSuffix(name, type));
            try (InputStream in = camera ? new FileInputStream(job.output)
                    : app.getContentResolver().openInputStream(uri);
                 FileOutputStream out = new FileOutputStream(copy)) {
                if (in == null) throw new IOException();
                byte[] buffer = new byte[65536];
                long total = 0;
                while (true) {
                    if (active != job) throw new IOException();
                    int len = in.read(buffer);
                    if (len < 0) break;
                    total += len;
                    if (total > MAX) throw new TooLarge();
                    out.write(buffer, 0, len);
                }
            }
            complete(job, copy, safeName(name), type == null ? "" : type, 0);
        } catch (IOException | RuntimeException e) {
            fail(job, copy, e instanceof TooLarge ? "size" : "io");
        } finally {
            if (job.output != null) job.output.delete();
        }
    }

    static Bitmap orient(Bitmap image, File file) {
        if (image == null) return null;
        try {
            ExifInterface exif = new ExifInterface(file.getPath());
            Matrix transform = new Matrix();
            switch (exif.getAttributeInt(ExifInterface.TAG_ORIENTATION, 1)) {
                case ExifInterface.ORIENTATION_ROTATE_90: transform.setRotate(90); break;
                case ExifInterface.ORIENTATION_ROTATE_180: transform.setRotate(180); break;
                case ExifInterface.ORIENTATION_ROTATE_270: transform.setRotate(270); break;
                case ExifInterface.ORIENTATION_FLIP_HORIZONTAL: transform.setScale(-1, 1); break;
                case ExifInterface.ORIENTATION_FLIP_VERTICAL: transform.setScale(1, -1); break;
                case ExifInterface.ORIENTATION_TRANSPOSE:
                    transform.setRotate(90); transform.postScale(-1, 1); break;
                case ExifInterface.ORIENTATION_TRANSVERSE:
                    transform.setRotate(270); transform.postScale(-1, 1); break;
                default: return image;
            }
            Bitmap rotated = Bitmap.createBitmap(image, 0, 0, image.getWidth(), image.getHeight(),
                transform, false);
            if (rotated != image) image.recycle();
            return rotated;
        } catch (IOException | RuntimeException ignored) { return image; }
    }

    // A small, bounded preview only. The file sent by Link stays byte-for-byte original.
    private static JSONArray preview(File file, String type) {
        final int side = 64;
        JSONArray colors = new JSONArray();
        try {
            Bitmap image;
            if (type.startsWith("image/")) {
                BitmapFactory.Options opts = new BitmapFactory.Options();
                opts.inJustDecodeBounds = true;
                BitmapFactory.decodeFile(file.getPath(), opts);
                opts.inJustDecodeBounds = false;
                opts.inSampleSize = 1;
                int extent = Math.max(opts.outWidth, opts.outHeight);
                if (extent < 1 || extent > 65535) return colors;
                while (extent / opts.inSampleSize > 320) opts.inSampleSize *= 2;
                image = orient(BitmapFactory.decodeFile(file.getPath(), opts), file);
            } else if (type.startsWith("video/")) {
                if (android.os.Build.VERSION.SDK_INT >= 29) {
                    image = ThumbnailUtils.createVideoThumbnail(file, new android.util.Size(128, 128), null);
                } else {
                    image = ThumbnailUtils.createVideoThumbnail(file.getPath(),
                        MediaStore.Video.Thumbnails.MICRO_KIND);
                }
            } else return colors;
            if (image == null) return colors;
            Bitmap thumb = ThumbnailUtils.extractThumbnail(image, side, side,
                ThumbnailUtils.OPTIONS_RECYCLE_INPUT);
            int[] pixels = new int[side * side];
            thumb.getPixels(pixels, 0, side, 0, 0, side, side);
            thumb.recycle();
            for (int color : pixels) colors.put(color);
        } catch (IOException | RuntimeException ignored) {}
        return colors;
    }

    private void complete(Job job, File file, String name, String type, int seconds) {
        if (file.length() <= 0) {
            fail(job, file, "empty");
            return;
        }
        JSONArray pixels = preview(file, type);
        app.runOnUiThread(() -> {
            if (active != job) {
                file.delete();
                return;
            }
            active = null;
            reply(job.id, "ready", file.getPath(), name, file.length(), type, seconds, pixels);
        });
    }

    private void fail(Job job, File file, String code) {
        if (file != null) file.delete();
        app.runOnUiThread(() -> {
            if (active != job) return;
            active = null;
            reply(job.id, "error", code);
        });
    }

    void permission(int code, int[] grants) {
        if (code != MICROPHONE) return;
        Job job = permission;
        permission = null;
        if (job == null || job != active) return;
        if (grants.length == 0 || grants[0] != PackageManager.PERMISSION_GRANTED) {
            cancel(job);
            reply(job.id, "error", "permission");
        } else {
            // A permission sheet interrupts the original press. Never start a
            // microphone after the user has let go of the record button.
            cancel(job);
            reply(job.id, "cancel");
        }
    }

    void resume() {
        foreground = true;
        if (CLEANED.compareAndSet(false, true)) {
            long startup = System.currentTimeMillis();
            io.execute(() -> {
                File[] files = directory().listFiles();
                if (files == null) return;
                for (File file : files) {
                    if (file.isFile() && file.lastModified() < startup &&
                            file.getName().matches("link-[0-9a-f-]+\\.(jpg|mp4|mov|mkv|avi|webm|bin|wav|mp3|m4a|ogg|flac)")) {
                        file.delete();
                    }
                }
            });
        }

    }

    private void record(Job job) {
        job.recording = true;
        io.execute(() -> {
            File file = null;
            AudioRecord recorder = null;
            final int rate = 16000;
            try {
                if (active != job) return;
                int buffer = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT);
                if (buffer <= 0) throw new IOException();
                recorder = new AudioRecord(MediaRecorder.AudioSource.MIC, rate,
                    AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT,
                    Math.max(buffer * 2, 8192));
                file = create(".wav");
                int bytes = 0;
                try (RandomAccessFile out = new RandomAccessFile(file, "rw")) {
                    if (active != job) throw new IOException();
                    recorder.startRecording();
                    if (recorder.getRecordingState() != AudioRecord.RECORDSTATE_RECORDING)
                        throw new IOException();
                    app.runOnUiThread(() -> {
                        if (active == job) reply(job.id, "recording");
                    });
                    out.seek(44);
                    byte[] chunk = new byte[3200];
                    VoiceGain levels=new VoiceGain();
                    while (active == job && !job.finish && bytes + chunk.length <= 90 * rate * 2) {
                        int n = recorder.read(chunk, 0, chunk.length, AudioRecord.READ_BLOCKING);
                        if (n <= 0 || (n & 1) != 0) throw new IOException();
                        levels.observe(chunk,n);
                        out.write(chunk, 0, n);
                        bytes += n;
                    }
                    recorder.stop();
                    job.recording = false;
                    if (active != job) throw new IOException();
                    if (bytes < 2 * rate / 5) {
                        fail(job, file, "empty");
                        return;
                    }
                    int peak=levels.reference();
                    if (peak < 8) {
                        fail(job,file,"silent");
                        return;
                    }
                    if (peak < 26000) {
                        for (int offset = 0; offset < bytes; offset += chunk.length) {
                            if (active != job) throw new IOException();
                            int n = Math.min(chunk.length, bytes - offset);
                            out.seek(44 + offset);
                            out.readFully(chunk, 0, n);
                            VoiceGain.apply(chunk,n,peak);
                            out.seek(44 + offset);
                            out.write(chunk, 0, n);
                        }
                    }
                    out.seek(0);
                    out.write(wavHeader(rate, bytes));
                }
                int seconds = (bytes + 2 * rate - 1) / (2 * rate);
                complete(job, file, "voice-" + seconds + "s-" + System.currentTimeMillis() + ".wav",
                    "audio/wav", seconds);
            } catch (IOException | RuntimeException e) {
                fail(job, file, "mic");
            } finally {
                if (recorder != null) recorder.release();
            }
        });
    }

    static byte[] wavHeader(int rate, int bytes) {
        return ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(0x46464952).putInt(bytes + 36).putInt(0x45564157).putInt(0x20746d66)
            .putInt(16).putShort((short)1).putShort((short)1).putInt(rate).putInt(rate * 2)
            .putShort((short)2).putShort((short)16).putInt(0x61746164).putInt(bytes).array();
    }

    private void play(long id, File file) {
        stopPlayback(false);
        if (!foreground || !directory().equals(file.getParentFile()) ||
                !file.getName().matches("link-[0-9a-f-]+\\.wav")) {
            reply(id, "playerror");
            return;
        }
        try {
            MediaPlayer media = new MediaPlayer();
            player = media;
            playing = id;
            media.setDataSource(file.getPath());
            media.setOnPreparedListener(p -> {
                if (player != p) return;
                try {
                    p.start();
                    reply(id, "playing");
                } catch (RuntimeException e) {
                    stopPlayback(false);
                    reply(id, "playerror");
                }
            });
            media.setOnCompletionListener(p -> { if (p == player) stopPlayback(true); });
            media.setOnErrorListener((p, what, extra) -> {
                if (player == p) {
                    stopPlayback(false);
                    reply(id, "playerror");
                }
                return true;
            });
            media.prepareAsync();
        } catch (IOException | RuntimeException e) {
            stopPlayback(false);
            reply(id, "playerror");
        }
    }

    private void stopPlayback(boolean notify) {
        if (player == null) return;
        MediaPlayer previous = player;
        player = null;
        previous.release();
        if (notify) reply(playing, "stopped");
        playing = 0;
    }

    void pause() {
        foreground = false;
        stopPlayback(true);
        Job job = active;
        if (job != null && job.recording) {
            cancel(job);
            reply(job.id, "error", "interrupted");
        }
    }

    void destroy() {
        destroyed = true;
        pause();
        if (active != null) cancel(active);
        io.shutdownNow();
    }

    // Only the single random URI temporarily granted to the camera is valid.
    // Nothing else in the cache or elsewhere can be resolved through this provider.
    public static final class Output extends ContentProvider {
        static volatile Uri granted;
        @Override public boolean onCreate() { return true; }
        private File resolve(Uri uri) {
            if (uri == null || !uri.equals(granted)) throw new SecurityException();
            return new File(new File(getContext().getCacheDir(), "link-attachments"),
                uri.getLastPathSegment());
        }
        @Override public String getType(Uri uri) {
            return resolve(uri).getName().endsWith(".mp4") ? "video/mp4" : "image/jpeg";
        }
        @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
            return ParcelFileDescriptor.open(resolve(uri), ParcelFileDescriptor.parseMode(mode));
        }
        @Override public Cursor query(Uri uri, String[] projection, String filter,
                String[] args, String sort) {
            File file = resolve(uri);
            if (projection == null) projection = new String[]{
                OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
            MatrixCursor result = new MatrixCursor(projection);
            MatrixCursor.RowBuilder row = result.newRow();
            for (String key : projection) {
                if (OpenableColumns.SIZE.equals(key)) row.add(file.length());
                else if (OpenableColumns.DISPLAY_NAME.equals(key)) row.add(file.getName());
                else row.add(null);
            }
            return result;
        }
        @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }
        @Override public int delete(Uri uri, String filter, String[] args) { return 0; }
        @Override public int update(Uri uri, ContentValues values, String filter, String[] args) { return 0; }
    }
}
