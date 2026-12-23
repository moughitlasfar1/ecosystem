import android.content.ClipData;
import android.hardware.input.InputManager;
import android.os.IBinder;
import android.os.SystemClock;
import android.util.Base64;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.PrintWriter;
import java.io.RandomAccessFile;
import java.lang.reflect.Method;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Persistent zero-latency Android input injector (~2ms per event vs ~2000ms for `input keyevent`).
 *
 * Modes:
 *   1. Stdin mode (used by PC ADB bridge):
 *      CLASSPATH=/data/local/tmp/fast_input.dex app_process / FastInputDaemon
 *   2. Authenticated localhost TCP daemon mode (used by TV peer server so Phone -> TV works with PC OFF):
 *      CLASSPATH=/data/local/tmp/fast_input.dex app_process / FastInputDaemon --tcp 8905 --token-file /path/to/token
 *      (or --token <secret>)
 *
 * Authenticated TCP line protocol:
 *   First line MUST be: auth <shared_secret>
 * Subsequent lines:
 *     key <keycode>
 *     longpress <keycode>
 *     tap <x> <y>
 *     swipe <x1> <y1> <x2> <y2> <duration_ms>
 *     mouse_move <dx> <dy>
 *     mouse_click <left|right|middle> <click|down|up>
 *     mouse_scroll <dx> <dy>
 *     mouse_hide
 *     mouse_status
 *     text <raw_text>
 */
public class FastInputDaemon {
    private static Object inputManagerInstance;
    private static Method injectMethod;

    private static void initInjector() throws Exception {
        try {
            Class<?> globalCls = Class.forName("android.hardware.input.InputManagerGlobal");
            Method getInstance = globalCls.getMethod("getInstance");
            inputManagerInstance = getInstance.invoke(null);
            injectMethod = globalCls.getMethod("injectInputEvent", InputEvent.class, int.class);
            return;
        } catch (Throwable ignored) {
        }

        Method getInstance = InputManager.class.getMethod("getInstance");
        inputManagerInstance = getInstance.invoke(null);
        injectMethod = InputManager.class.getMethod("injectInputEvent", InputEvent.class, int.class);
    }

    private static synchronized void inject(InputEvent event) {
        try {
            injectMethod.invoke(inputManagerInstance, event, 0);
        } catch (Throwable t) {
            System.err.println("inject error: " + t);
        }
    }

    private static void sendKey(int keyCode) {
        long now = SystemClock.uptimeMillis();
        KeyEvent down = new KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0, 0,
                KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD);
        KeyEvent up = new KeyEvent(now, now, KeyEvent.ACTION_UP, keyCode, 0, 0,
                KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD);
        inject(down);
        inject(up);
    }

    private static void sendLongPress(final int keyCode) {
        new Thread(() -> {
            try {
                long downTime = SystemClock.uptimeMillis();
                KeyEvent down = new KeyEvent(
                        downTime,
                        downTime,
                        KeyEvent.ACTION_DOWN,
                        keyCode,
                        0,
                        0,
                        KeyCharacterMap.VIRTUAL_KEYBOARD,
                        0,
                        0,
                        InputDevice.SOURCE_KEYBOARD);
                inject(down);
                Thread.sleep(600);
                long holdTime = SystemClock.uptimeMillis();
                KeyEvent longDown = new KeyEvent(
                        downTime,
                        holdTime,
                        KeyEvent.ACTION_DOWN,
                        keyCode,
                        1,
                        0,
                        KeyCharacterMap.VIRTUAL_KEYBOARD,
                        0,
                        KeyEvent.FLAG_LONG_PRESS,
                        InputDevice.SOURCE_KEYBOARD);
                inject(longDown);
                Thread.sleep(60);
                long upTime = SystemClock.uptimeMillis();
                KeyEvent up = new KeyEvent(
                        downTime,
                        upTime,
                        KeyEvent.ACTION_UP,
                        keyCode,
                        0,
                        0,
                        KeyCharacterMap.VIRTUAL_KEYBOARD,
                        0,
                        0,
                        InputDevice.SOURCE_KEYBOARD);
                inject(up);
            } catch (Throwable t) {
                System.err.println("longpress error: " + t);
            }
        }).start();
    }

    private static void sendTap(float x, float y) {
        long now = SystemClock.uptimeMillis();
        MotionEvent down = MotionEvent.obtain(now, now, MotionEvent.ACTION_DOWN, x, y, 0);
        down.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        MotionEvent up = MotionEvent.obtain(now, now + 25, MotionEvent.ACTION_UP, x, y, 0);
        up.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        inject(down);
        inject(up);
        down.recycle();
        up.recycle();
    }

    private static void sendSwipe(float x1, float y1, float x2, float y2, int durationMs) {
        long start = SystemClock.uptimeMillis();
        int steps = Math.max(4, Math.min(24, durationMs / 16));
        MotionEvent down = MotionEvent.obtain(start, start, MotionEvent.ACTION_DOWN, x1, y1, 0);
        down.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        inject(down);
        down.recycle();

        for (int i = 1; i <= steps; i++) {
            float alpha = (float) i / (float) steps;
            float cx = x1 + (x2 - x1) * alpha;
            float cy = y1 + (y2 - y1) * alpha;
            long t = SystemClock.uptimeMillis();
            MotionEvent move = MotionEvent.obtain(start, t, MotionEvent.ACTION_MOVE, cx, cy, 0);
            move.setSource(InputDevice.SOURCE_TOUCHSCREEN);
            inject(move);
            move.recycle();
            try {
                Thread.sleep(Math.max(4, durationMs / steps));
            } catch (InterruptedException ignored) {
            }
        }

        MotionEvent up = MotionEvent.obtain(start, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, x2, y2, 0);
        up.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        inject(up);
        up.recycle();
    }

    private static void sendText(String text) {
        KeyCharacterMap kcm = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD);
        KeyEvent[] events = kcm.getEvents(text.toCharArray());
        if (events != null) {
            for (KeyEvent e : events) {
                inject(e);
            }
        }
    }

    // --- Native Linux /dev/uhid Virtual Mouse (Hardware OS Cursor with Fallback) ---

    private static final int UHID_DESTROY = 1;
    private static final int UHID_CREATE2 = 11;
    private static final int UHID_INPUT2 = 12;
    private static final int BUS_VIRTUAL = 0x06;
    private static final int UHID_CREATE2_SIZE = 4376;

    // 7-byte HID Mouse report: [buttons(1), dx(i16 LE), dy(i16 LE), vWheel(i8), hPan(i8)]
    private static final byte[] MOUSE_REPORT_DESC = new byte[] {
            0x05, 0x01,              // Usage Page (Generic Desktop)
            0x09, 0x02,              // Usage (Mouse)
            (byte) 0xA1, 0x01,       // Collection (Application)
            0x09, 0x01,              //   Usage (Pointer)
            (byte) 0xA1, 0x00,       //   Collection (Physical)
            0x05, 0x09,              //     Usage Page (Button)
            0x19, 0x01,              //     Usage Minimum (1)
            0x29, 0x05,              //     Usage Maximum (5)
            0x15, 0x00,              //     Logical Minimum (0)
            0x25, 0x01,              //     Logical Maximum (1)
            (byte) 0x95, 0x05,       //     Report Count (5)
            0x75, 0x01,              //     Report Size (1)
            (byte) 0x81, 0x02,       //     Input (Data, Var, Abs)
            (byte) 0x95, 0x01,       //     Report Count (1)
            0x75, 0x03,              //     Report Size (3)
            (byte) 0x81, 0x01,       //     Input (Const, Array, Abs)
            0x05, 0x01,              //     Usage Page (Generic Desktop)
            0x09, 0x30,              //     Usage (X)
            0x09, 0x31,              //     Usage (Y)
            0x16, 0x01, (byte) 0x80, //     Logical Minimum (-32767)
            0x26, (byte) 0xFF, 0x7F, //     Logical Maximum (32767)
            0x75, 0x10,              //     Report Size (16)
            (byte) 0x95, 0x02,       //     Report Count (2)
            (byte) 0x81, 0x06,       //     Input (Data, Var, Rel)
            0x09, 0x38,              //     Usage (Wheel)
            0x15, (byte) 0x81,       //     Logical Minimum (-127)
            0x25, 0x7F,              //     Logical Maximum (127)
            0x75, 0x08,              //     Report Size (8)
            (byte) 0x95, 0x01,       //     Report Count (1)
            (byte) 0x81, 0x06,       //     Input (Data, Var, Rel)
            0x05, 0x0C,              //     Usage Page (Consumer)
            0x0A, 0x38, 0x02,        //     Usage (AC Pan)
            0x15, (byte) 0x81,       //     Logical Minimum (-127)
            0x25, 0x7F,              //     Logical Maximum (127)
            0x75, 0x08,              //     Report Size (8)
            (byte) 0x95, 0x01,       //     Report Count (1)
            (byte) 0x81, 0x06,       //     Input (Data, Var, Rel)
            (byte) 0xC0,             //   End Collection (Physical)
            (byte) 0xC0              // End Collection (Application)
    };

    private static RandomAccessFile uhidRaf;
    private static FileOutputStream uhidOut;
    private static boolean uhidReady = false;
    private static boolean fallbackMouseActive = false;
    private static boolean uhidHookRegistered = false;
    private static int mouseButtonsMask = 0;
    private static float accMouseDx = 0f;
    private static float accMouseDy = 0f;
    private static float accScrollDx = 0f;
    private static float accScrollDy = 0f;
    private static float fallbackX = 960f;
    private static float fallbackY = 540f;
    private static long fallbackDownTime = 0L;

    private static void putLe16(byte[] buf, int off, int val) {
        buf[off] = (byte) (val & 0xFF);
        buf[off + 1] = (byte) ((val >> 8) & 0xFF);
    }

    private static void putLe32(byte[] buf, int off, int val) {
        buf[off] = (byte) (val & 0xFF);
        buf[off + 1] = (byte) ((val >> 8) & 0xFF);
        buf[off + 2] = (byte) ((val >> 16) & 0xFF);
        buf[off + 3] = (byte) ((val >> 24) & 0xFF);
    }

    private static void putAsciiFixed(byte[] buf, int off, int maxLen, String s) {
        byte[] bytes = s.getBytes(StandardCharsets.US_ASCII);
        int copyLen = Math.min(bytes.length, maxLen - 1);
        System.arraycopy(bytes, 0, buf, off, copyLen);
    }

    private static synchronized void registerUhidShutdownHook() {
        if (uhidHookRegistered) return;
        uhidHookRegistered = true;
        try {
            Runtime.getRuntime().addShutdownHook(new Thread(() -> {
                try {
                    hideMouse();
                } catch (Throwable ignored) {
                }
            }));
        } catch (Throwable ignored) {
        }
    }

    private static synchronized boolean ensureMouseReady() {
        if (uhidReady && uhidOut != null) return true;
        if (fallbackMouseActive) return false;
        registerUhidShutdownHook();
        try {
            final RandomAccessFile raf = new RandomAccessFile("/dev/uhid", "rw");
            final FileOutputStream out = new FileOutputStream(raf.getFD());
            final FileInputStream in = new FileInputStream(raf.getFD());

            byte[] create = new byte[UHID_CREATE2_SIZE];
            putLe32(create, 0, UHID_CREATE2);
            putAsciiFixed(create, 4, 128, "Ecosystem Virtual Mouse");
            putAsciiFixed(create, 132, 64, "ecosystem/uhid/mouse");
            putAsciiFixed(create, 196, 64, "ecosystem-mouse");
            putLe16(create, 260, MOUSE_REPORT_DESC.length);
            putLe16(create, 262, BUS_VIRTUAL);
            putLe32(create, 264, 0x18d1);
            putLe32(create, 268, 0x4ee7);
            putLe32(create, 272, 1);
            putLe32(create, 276, 0);
            System.arraycopy(MOUSE_REPORT_DESC, 0, create, 280, MOUSE_REPORT_DESC.length);

            out.write(create);
            out.flush();

            Thread drainThread = new Thread(() -> {
                byte[] ev = new byte[UHID_CREATE2_SIZE];
                try {
                    while (in.read(ev) >= 0) {
                        // Drain kernel UHID_START / UHID_OPEN / output events so fd never stalls.
                    }
                } catch (Throwable ignored) {
                }
            });
            drainThread.setDaemon(true);
            drainThread.setName("EcosystemUhidDrain");
            drainThread.start();

            uhidRaf = raf;
            uhidOut = out;
            uhidReady = true;
            try {
                Thread.sleep(180);
            } catch (InterruptedException ignored) {
            }
            return true;
        } catch (Throwable t) {
            System.err.println("uhid init failed, falling back to SOURCE_MOUSE: " + t);
            fallbackMouseActive = true;
            return false;
        }
    }

    private static synchronized void writeUhidReport(int buttons, int dx, int dy, int vWheel, int hPan) {
        if (!uhidReady || uhidOut == null) return;
        byte[] pkt = new byte[13];
        putLe32(pkt, 0, UHID_INPUT2);
        putLe16(pkt, 4, 7);
        pkt[6] = (byte) (buttons & 0x1F);
        putLe16(pkt, 7, dx);
        putLe16(pkt, 9, dy);
        pkt[11] = (byte) (vWheel & 0xFF);
        pkt[12] = (byte) (hPan & 0xFF);
        try {
            uhidOut.write(pkt);
            uhidOut.flush();
        } catch (Throwable t) {
            System.err.println("uhid write error, resetting device: " + t);
            hideMouse();
            fallbackMouseActive = true;
        }
    }

    private static void injectFallbackMouse(int action, int buttonState, float x, float y, float hScroll, float vScroll) {
        long now = SystemClock.uptimeMillis();
        if (action == MotionEvent.ACTION_DOWN) {
            fallbackDownTime = now;
        }
        long downTime = (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_UP)
                ? (fallbackDownTime > 0 ? fallbackDownTime : now)
                : now;
        MotionEvent.PointerProperties[] props = new MotionEvent.PointerProperties[] { new MotionEvent.PointerProperties() };
        props[0].id = 0;
        props[0].toolType = MotionEvent.TOOL_TYPE_MOUSE;
        MotionEvent.PointerCoords[] coords = new MotionEvent.PointerCoords[] { new MotionEvent.PointerCoords() };
        coords[0].x = x;
        coords[0].y = y;
        coords[0].pressure = (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE) ? 1f : 0f;
        coords[0].size = 1f;
        coords[0].setAxisValue(MotionEvent.AXIS_HSCROLL, hScroll);
        coords[0].setAxisValue(MotionEvent.AXIS_VSCROLL, vScroll);
        MotionEvent ev = MotionEvent.obtain(
                downTime,
                now,
                action,
                1,
                props,
                coords,
                0,
                buttonState,
                1f,
                1f,
                -1,
                0,
                InputDevice.SOURCE_MOUSE,
                0
        );
        inject(ev);
        ev.recycle();
    }

    private static int clampInt(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
    }

    private static int mapMouseButtonMask(String button) {
        if ("right".equals(button)) return 0x02;
        if ("middle".equals(button)) return 0x04;
        return 0x01;
    }

    private static synchronized void sendMouseMove(float dx, float dy) {
        if (!Float.isFinite(dx) || !Float.isFinite(dy)) return;
        dx = Math.max(-2000f, Math.min(2000f, dx));
        dy = Math.max(-2000f, Math.min(2000f, dy));
        if (ensureMouseReady()) {
            accMouseDx += dx;
            accMouseDy += dy;
            int ix = (int) accMouseDx;
            int iy = (int) accMouseDy;
            if (ix == 0 && iy == 0) return;
            accMouseDx -= ix;
            accMouseDy -= iy;
            ix = clampInt(ix, -32767, 32767);
            iy = clampInt(iy, -32767, 32767);
            writeUhidReport(mouseButtonsMask, ix, iy, 0, 0);
        } else {
            fallbackX = Math.max(0f, Math.min(1920f, fallbackX + dx));
            fallbackY = Math.max(0f, Math.min(1080f, fallbackY + dy));
            int action = (mouseButtonsMask & 0x01) != 0 ? MotionEvent.ACTION_MOVE : MotionEvent.ACTION_HOVER_MOVE;
            injectFallbackMouse(action, mouseButtonsMask, fallbackX, fallbackY, 0f, 0f);
        }
    }

    private static synchronized void sendMouseClick(String button, String state) {
        int mask = mapMouseButtonMask(button);
        if (ensureMouseReady()) {
            if ("down".equals(state)) {
                mouseButtonsMask |= mask;
                writeUhidReport(mouseButtonsMask, 0, 0, 0, 0);
            } else if ("up".equals(state)) {
                mouseButtonsMask &= ~mask;
                writeUhidReport(mouseButtonsMask, 0, 0, 0, 0);
            } else {
                mouseButtonsMask |= mask;
                writeUhidReport(mouseButtonsMask, 0, 0, 0, 0);
                try {
                    Thread.sleep(25);
                } catch (InterruptedException ignored) {
                }
                mouseButtonsMask &= ~mask;
                writeUhidReport(mouseButtonsMask, 0, 0, 0, 0);
            }
        } else {
            if ("down".equals(state)) {
                mouseButtonsMask |= mask;
                injectFallbackMouse(MotionEvent.ACTION_DOWN, mouseButtonsMask, fallbackX, fallbackY, 0f, 0f);
            } else if ("up".equals(state)) {
                mouseButtonsMask &= ~mask;
                injectFallbackMouse(MotionEvent.ACTION_UP, mouseButtonsMask, fallbackX, fallbackY, 0f, 0f);
            } else {
                mouseButtonsMask |= mask;
                injectFallbackMouse(MotionEvent.ACTION_DOWN, mouseButtonsMask, fallbackX, fallbackY, 0f, 0f);
                try {
                    Thread.sleep(25);
                } catch (InterruptedException ignored) {
                }
                mouseButtonsMask &= ~mask;
                injectFallbackMouse(MotionEvent.ACTION_UP, mouseButtonsMask, fallbackX, fallbackY, 0f, 0f);
            }
        }
    }

    private static synchronized void sendMouseScroll(float dx, float dy) {
        if (!Float.isFinite(dx) || !Float.isFinite(dy)) return;
        dx = Math.max(-500f, Math.min(500f, dx));
        dy = Math.max(-500f, Math.min(500f, dy));
        if (ensureMouseReady()) {
            // Invert vertical axis: browser/Wayland positive dy = scroll down, HID negative Wheel = scroll down.
            accScrollDx += dx;
            accScrollDy += -dy;
            int hPan = clampInt((int) accScrollDx, -127, 127);
            int vWheel = clampInt((int) accScrollDy, -127, 127);
            if (hPan == 0 && vWheel == 0) return;
            accScrollDx -= hPan;
            accScrollDy -= vWheel;
            writeUhidReport(mouseButtonsMask, 0, 0, vWheel, hPan);
        } else {
            injectFallbackMouse(MotionEvent.ACTION_SCROLL, mouseButtonsMask, fallbackX, fallbackY, dx, -dy);
        }
    }

    private static synchronized void hideMouse() {
        if (mouseButtonsMask != 0 && uhidReady && uhidOut != null) {
            writeUhidReport(0, 0, 0, 0, 0);
        }
        mouseButtonsMask = 0;
        accMouseDx = 0f;
        accMouseDy = 0f;
        accScrollDx = 0f;
        accScrollDy = 0f;
        fallbackMouseActive = false;
        if (uhidOut != null) {
            try {
                byte[] destroy = new byte[4];
                putLe32(destroy, 0, UHID_DESTROY);
                uhidOut.write(destroy);
                uhidOut.flush();
            } catch (Throwable ignored) {
            }
            try { uhidOut.close(); } catch (Throwable ignored) {}
            uhidOut = null;
        }
        if (uhidRaf != null) {
            try { uhidRaf.close(); } catch (Throwable ignored) {}
            uhidRaf = null;
        }
        uhidReady = false;
    }

    private static synchronized String getMouseStatus() {
        if (uhidReady) return "MOUSE uhid";
        if (fallbackMouseActive) return "MOUSE fallback";
        return "MOUSE idle";
    }

    private static boolean isValidPackage(String pkg) {
        if (pkg == null || pkg.isEmpty() || pkg.length() > 160 || !pkg.contains(".")) {
            return false;
        }
        for (int i = 0; i < pkg.length(); i++) {
            char c = pkg.charAt(i);
            boolean ok = (c >= 'A' && c <= 'Z') ||
                    (c >= 'a' && c <= 'z') ||
                    (c >= '0' && c <= '9') ||
                    c == '.' || c == '_';
            if (!ok) return false;
        }
        return true;
    }

    private static boolean isAllowedViewUri(String url) {
        if (url == null || url.isEmpty() || url.length() > 2048) return false;
        for (int i = 0; i < url.length(); i++) {
            char c = url.charAt(i);
            if (Character.isISOControl(c)) return false;
        }
        String lower = url.toLowerCase();
        return lower.startsWith("https://") ||
                lower.startsWith("http://") ||
                lower.startsWith("market://") ||
                lower.startsWith("spotify:") ||
                lower.startsWith("stremio:") ||
                lower.startsWith("vnd.youtube:");
    }

    private static String mapSearchAction(String key) {
        if ("MEDIA_PLAY_FROM_SEARCH".equals(key)) {
            return "android.media.action.MEDIA_PLAY_FROM_SEARCH";
        }
        if ("GOOGLE_SEARCH".equals(key)) {
            return "com.google.android.googlequicksearchbox.GOOGLE_SEARCH";
        }
        if ("GLOBAL_SEARCH".equals(key)) {
            return "android.search.action.GLOBAL_SEARCH";
        }
        if ("SEARCH".equals(key)) {
            return "android.intent.action.SEARCH";
        }
        return null;
    }

    private static final class CmdResult {
        final int exitCode;
        final String output;
        CmdResult(int exitCode, String output) {
            this.exitCode = exitCode;
            this.output = output;
        }
    }

    private static CmdResult runArgv(String... argv) {
        Process proc = null;
        try {
            ProcessBuilder pb = new ProcessBuilder(argv);
            pb.redirectErrorStream(true);
            proc = pb.start();
            ByteArrayOutputStream baos = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int total = 0;
            try (InputStream is = proc.getInputStream()) {
                int n;
                while ((n = is.read(buf)) != -1) {
                    if (total < 512 * 1024) {
                        int keep = Math.min(n, 512 * 1024 - total);
                        baos.write(buf, 0, keep);
                        total += keep;
                    }
                }
            }
            int code = proc.waitFor();
            return new CmdResult(code, new String(baos.toByteArray(), StandardCharsets.UTF_8));
        } catch (Throwable t) {
            return new CmdResult(-1, t.toString());
        } finally {
            if (proc != null) {
                try { proc.destroy(); } catch (Throwable ignored) {}
            }
        }
    }

    private static boolean handleLaunchCommand(String pkg) {
        if (!isValidPackage(pkg)) return false;
        CmdResult r1 = runArgv("monkey", "-p", pkg, "-c", "android.intent.category.LEANBACK_LAUNCHER", "1");
        if (r1.exitCode == 0) return true;
        CmdResult r2 = runArgv("monkey", "-p", pkg, "1");
        return r2.exitCode == 0;
    }

    private static boolean handleViewCommand(String pkg, String url) {
        if (!isValidPackage(pkg) || !isAllowedViewUri(url)) return false;
        CmdResult res = runArgv("am", "start", "-a", "android.intent.action.VIEW", "-d", url, "-p", pkg);
        return res.exitCode == 0 && !res.output.contains("Error: Activity") && !res.output.contains("Error:");
    }

    private static boolean handleSearchCommand(String actionKey, String pkg, String b64Query) {
        String intentAction = mapSearchAction(actionKey);
        if (intentAction == null || !isValidPackage(pkg) || b64Query == null || b64Query.isEmpty()) {
            return false;
        }
        String query;
        try {
            byte[] decoded = Base64.decode(b64Query, Base64.DEFAULT);
            String raw = new String(decoded, StandardCharsets.UTF_8);
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < raw.length(); i++) {
                char c = raw.charAt(i);
                sb.append(Character.isISOControl(c) ? ' ' : c);
            }
            query = sb.toString().trim();
        } catch (Throwable t) {
            return false;
        }
        if (query.isEmpty()) return false;
        CmdResult res = runArgv("am", "start", "-a", intentAction, "--es", "query", query, "-p", pkg);
        return res.exitCode == 0 && !res.output.contains("Error: Activity") && !res.output.contains("Error:");
    }

    private static final Pattern FOCUS_PKG_PATTERN = Pattern.compile("([A-Za-z0-9._]+)\\/");

    private static String handleQueryFocus() {
        String pkg = "none";
        CmdResult win = runArgv("dumpsys", "window");
        if (win.output != null) {
            String[] lines = win.output.split("\n");
            for (String l : lines) {
                if (l.contains("mCurrentFocus=") || l.contains("mFocusedApp=")) {
                    Matcher m = FOCUS_PKG_PATTERN.matcher(l);
                    if (m.find()) {
                        String candidate = m.group(1);
                        if (isValidPackage(candidate)) {
                            pkg = candidate;
                            if (l.contains("mCurrentFocus=")) break;
                        }
                    }
                }
            }
        }
        String inputShown = "0";
        CmdResult ime = runArgv("dumpsys", "input_method");
        if (ime.output != null && ime.output.contains("mInputShown=true")) {
            inputShown = "1";
        }
        return "FOCUS " + pkg + " " + inputShown;
    }

    private static String handleQueryMedia() {
        StringBuilder compact = new StringBuilder();
        CmdResult mediaRes = runArgv("dumpsys", "media_session");
        if (mediaRes.output != null) {
            boolean inStack = false;
            for (String raw : mediaRes.output.split("\n")) {
                String trimmed = raw.trim();
                if (trimmed.startsWith("Sessions Stack")) {
                    inStack = true;
                    compact.append(raw).append('\n');
                    continue;
                }
                if (!inStack) continue;
                if (!raw.isEmpty() && !raw.startsWith(" ") && !raw.startsWith("\t")) {
                    break;
                }
                if (trimmed.startsWith("package=") ||
                        trimmed.startsWith("active=") ||
                        trimmed.startsWith("state=PlaybackState") ||
                        trimmed.startsWith("metadata:") ||
                        trimmed.startsWith("Sessions Stack")) {
                    compact.append(raw).append('\n');
                }
            }
        }
        compact.append("===ECOSYSTEM_AUDIO===\n");
        CmdResult audioRes = runArgv("dumpsys", "audio");
        if (audioRes.output != null) {
            boolean inMusic = false;
            int count = 0;
            for (String raw : audioRes.output.split("\n")) {
                if (raw.contains("STREAM_MUSIC:")) {
                    inMusic = true;
                }
                if (inMusic) {
                    compact.append(raw).append('\n');
                    count++;
                    if (count >= 12) break;
                }
            }
        }
        String b64 = Base64.encodeToString(
                compact.toString().getBytes(StandardCharsets.UTF_8),
                Base64.NO_WRAP
        );
        return "MEDIA " + b64;
    }

    private static Object clipboardService;
    private static Method getPrimaryClipMethod;
    private static Method setPrimaryClipMethod;

    private static synchronized boolean initClipboard() {
        if (clipboardService != null) return true;
        try {
            Class<?> smCls = Class.forName("android.os.ServiceManager");
            Method getService = smCls.getMethod("getService", String.class);
            IBinder binder = (IBinder) getService.invoke(null, "clipboard");
            if (binder == null) return false;
            Class<?> stubCls = Class.forName("android.content.IClipboard$Stub");
            Method asInterface = stubCls.getMethod("asInterface", IBinder.class);
            clipboardService = asInterface.invoke(null, binder);
            return clipboardService != null;
        } catch (Throwable t) {
            return false;
        }
    }

    private static Object[] buildClipboardArgs(Method m, ClipData clipToSet) {
        Class<?>[] params = m.getParameterTypes();
        Object[] args = new Object[params.length];
        boolean usedString = false;
        for (int i = 0; i < params.length; i++) {
            Class<?> p = params[i];
            if (p == ClipData.class) {
                if (clipToSet == null) return null;
                args[i] = clipToSet;
            } else if (p == String.class) {
                args[i] = usedString ? null : "com.android.shell";
                usedString = true;
            } else if (p == int.class || p == Integer.class) {
                args[i] = 0;
            } else if (p == boolean.class || p == Boolean.class) {
                args[i] = false;
            } else {
                return null;
            }
        }
        return args;
    }

    private static synchronized String handleClipGet() {
        if (!initClipboard()) return "CLIP ";
        Method cached = getPrimaryClipMethod;
        if (cached != null) {
            try {
                Object[] args = buildClipboardArgs(cached, null);
                if (args != null) {
                    ClipData clip = (ClipData) cached.invoke(clipboardService, args);
                    return encodeClipDataReply(clip);
                }
            } catch (Throwable ignored) {
                getPrimaryClipMethod = null;
            }
        }
        for (Method m : clipboardService.getClass().getMethods()) {
            if (!"getPrimaryClip".equals(m.getName()) || m.getReturnType() != ClipData.class) {
                continue;
            }
            Object[] args = buildClipboardArgs(m, null);
            if (args == null) continue;
            try {
                ClipData clip = (ClipData) m.invoke(clipboardService, args);
                getPrimaryClipMethod = m;
                return encodeClipDataReply(clip);
            } catch (Throwable ignored) {
            }
        }
        return "CLIP ";
    }

    private static String encodeClipDataReply(ClipData clip) {
        if (clip == null || clip.getItemCount() <= 0) return "CLIP ";
        ClipData.Item item = clip.getItemAt(0);
        CharSequence cs = item != null ? item.getText() : null;
        if (cs == null || cs.length() == 0) return "CLIP ";
        String s = cs.toString();
        if (s.length() > 262144) s = s.substring(0, 262144);
        byte[] utf8 = s.getBytes(StandardCharsets.UTF_8);
        return "CLIP " + Base64.encodeToString(utf8, Base64.NO_WRAP);
    }

    private static synchronized boolean handleClipSet(String b64) {
        if (b64 == null || b64.isEmpty() || !initClipboard()) return false;
        String text;
        try {
            byte[] decoded = Base64.decode(b64, Base64.DEFAULT);
            text = new String(decoded, StandardCharsets.UTF_8);
        } catch (Throwable t) {
            return false;
        }
        if (text.isEmpty()) return false;
        ClipData clip = ClipData.newPlainText("EcosystemSync", text);
        Method cached = setPrimaryClipMethod;
        if (cached != null) {
            try {
                Object[] args = buildClipboardArgs(cached, clip);
                if (args != null) {
                    cached.invoke(clipboardService, args);
                    return true;
                }
            } catch (Throwable ignored) {
                setPrimaryClipMethod = null;
            }
        }
        for (Method m : clipboardService.getClass().getMethods()) {
            if (!"setPrimaryClip".equals(m.getName())) continue;
            Object[] args = buildClipboardArgs(m, clip);
            if (args == null) continue;
            try {
                m.invoke(clipboardService, args);
                setPrimaryClipMethod = m;
                return true;
            } catch (Throwable ignored) {
            }
        }
        return false;
    }

    private static void handleLine(String line, PrintWriter replyWriter) {
        if (line == null || line.isEmpty()) return;
        try {
            if (line.startsWith("key ")) {
                sendKey(Integer.parseInt(line.substring(4).trim()));
            } else if (line.startsWith("longpress ")) {
                sendLongPress(Integer.parseInt(line.substring(10).trim()));
            } else if (line.startsWith("tap ")) {
                String[] p = line.substring(4).trim().split("\\s+");
                if (p.length >= 2) {
                    sendTap(Float.parseFloat(p[0]), Float.parseFloat(p[1]));
                }
            } else if (line.startsWith("swipe ")) {
                String[] p = line.substring(6).trim().split("\\s+");
                if (p.length >= 5) {
                    sendSwipe(Float.parseFloat(p[0]), Float.parseFloat(p[1]),
                            Float.parseFloat(p[2]), Float.parseFloat(p[3]),
                            Integer.parseInt(p[4]));
                }
            } else if (line.startsWith("mouse_move ")) {
                String[] p = line.substring(11).trim().split("\\s+");
                if (p.length >= 2) {
                    sendMouseMove(Float.parseFloat(p[0]), Float.parseFloat(p[1]));
                }
            } else if (line.startsWith("mouse_click ")) {
                String[] p = line.substring(12).trim().split("\\s+");
                if (p.length >= 2) {
                    sendMouseClick(p[0], p[1]);
                }
            } else if (line.startsWith("mouse_scroll ")) {
                String[] p = line.substring(13).trim().split("\\s+");
                if (p.length >= 2) {
                    sendMouseScroll(Float.parseFloat(p[0]), Float.parseFloat(p[1]));
                }
            } else if ("mouse_hide".equals(line.trim())) {
                hideMouse();
                if (replyWriter != null) replyWriter.println("OK");
            } else if ("mouse_status".equals(line.trim())) {
                String out = getMouseStatus();
                if (replyWriter != null) replyWriter.println(out);
            } else if ("expand_notifications".equals(line.trim())) {
                CmdResult res = runArgv("cmd", "statusbar", "expand-notifications");
                if (replyWriter != null) replyWriter.println(res.exitCode == 0 ? "OK" : "ERR");
            } else if (line.startsWith("text ")) {
                sendText(line.substring(5));
            } else if (line.startsWith("launch ")) {
                boolean ok = handleLaunchCommand(line.substring(7).trim());
                if (replyWriter != null) replyWriter.println(ok ? "OK" : "ERR");
            } else if (line.startsWith("view ")) {
                String[] p = line.substring(5).trim().split("\\s+", 2);
                boolean ok = p.length == 2 && handleViewCommand(p[0], p[1]);
                if (replyWriter != null) replyWriter.println(ok ? "OK" : "ERR");
            } else if (line.startsWith("search ")) {
                String[] p = line.substring(7).trim().split("\\s+", 3);
                boolean ok = p.length == 3 && handleSearchCommand(p[0], p[1], p[2]);
                if (replyWriter != null) replyWriter.println(ok ? "OK" : "ERR");
            } else if ("query_focus".equals(line.trim())) {
                String out = handleQueryFocus();
                if (replyWriter != null) replyWriter.println(out);
            } else if ("query_media".equals(line.trim())) {
                String out = handleQueryMedia();
                if (replyWriter != null) replyWriter.println(out);
            } else if ("clip_get".equals(line.trim())) {
                String out = handleClipGet();
                if (replyWriter != null) replyWriter.println(out);
            } else if (line.startsWith("clip_set ")) {
                boolean ok = handleClipSet(line.substring(9).trim());
                if (replyWriter != null) replyWriter.println(ok ? "OK" : "ERR");
            }
        } catch (Throwable t) {
            System.err.println("cmd error: " + t);
            String trimmed = line.trim();
            if (replyWriter != null && (
                    trimmed.startsWith("launch ") ||
                    trimmed.startsWith("view ") ||
                    trimmed.startsWith("search ") ||
                    trimmed.startsWith("clip_set ") ||
                    "expand_notifications".equals(trimmed) ||
                    "mouse_hide".equals(trimmed) ||
                    "mouse_status".equals(trimmed) ||
                    "query_focus".equals(trimmed) ||
                    "query_media".equals(trimmed) ||
                    "clip_get".equals(trimmed))) {
                replyWriter.println("ERR");
            }
        }
    }

    private static boolean constantTimeEquals(String a, String b) {
        if (a == null || b == null) return false;
        return MessageDigest.isEqual(
                a.getBytes(StandardCharsets.UTF_8),
                b.getBytes(StandardCharsets.UTF_8)
        );
    }

    private static String readTokenFile(String path) throws Exception {
        File file = new File(path);
        try (BufferedReader br = new BufferedReader(
                new InputStreamReader(new FileInputStream(file), StandardCharsets.UTF_8))) {
            String line = br.readLine();
            return line == null ? "" : line.trim();
        }
    }

    private static String resolveActiveToken(final String fallbackToken, final String tokenFilePath) {
        if (tokenFilePath != null && !tokenFilePath.isEmpty()) {
            try {
                String latest = readTokenFile(tokenFilePath);
                if (latest.length() >= 16) {
                    return latest;
                }
            } catch (Throwable ignored) {
            }
        }
        return fallbackToken;
    }

    private static void runTcpServer(int port, final String requiredToken, final String tokenFilePath) throws Exception {
        if (requiredToken == null || requiredToken.length() < 16) {
            throw new IllegalArgumentException(
                    "Refusing to start TCP daemon without a strong --token or --token-file (>= 16 chars)");
        }
        ServerSocket server = new ServerSocket(port, 16, InetAddress.getByName("127.0.0.1"));
        System.out.println("READY_TCP:" + port);
        System.out.flush();

        while (true) {
            final Socket client = server.accept();
            client.setTcpNoDelay(true);
            new Thread(() -> {
                try (Socket s = client;
                     BufferedReader br = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));
                     PrintWriter pw = new PrintWriter(s.getOutputStream(), true)) {
                    pw.println("READY_AUTH_REQUIRED");
                    String firstLine = br.readLine();
                    if (firstLine == null || !firstLine.startsWith("auth ")) {
                        pw.println("ERR UNAUTHENTICATED");
                        return;
                    }
                    String candidate = firstLine.substring(5).trim();
                    String expected = resolveActiveToken(requiredToken, tokenFilePath);
                    if (!constantTimeEquals(candidate, expected)) {
                        pw.println("ERR UNAUTHENTICATED");
                        return;
                    }
                    pw.println("OK");

                    String line;
                    while ((line = br.readLine()) != null) {
                        handleLine(line, pw);
                    }
                } catch (Throwable ignored) {
                }
            }).start();
        }
    }

    public static void main(String[] args) throws Exception {
        initInjector();
        if (args.length >= 2 && "--tcp".equals(args[0])) {
            int port = Integer.parseInt(args[1]);
            String token = null;
            String tokenFilePath = null;
            for (int i = 2; i < args.length - 1; i++) {
                if ("--token".equals(args[i])) {
                    token = args[i + 1].trim();
                } else if ("--token-file".equals(args[i])) {
                    tokenFilePath = args[i + 1];
                    token = readTokenFile(tokenFilePath);
                }
            }
            runTcpServer(port, token, tokenFilePath);
            return;
        }

        System.out.println("READY");
        System.out.flush();
        BufferedReader reader = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = reader.readLine()) != null) {
            handleLine(line, null);
        }
    }
}
