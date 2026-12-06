import android.hardware.input.InputManager;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.InputStreamReader;
import java.io.PrintWriter;
import java.lang.reflect.Method;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;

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

    private static void handleLine(String line) {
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
            } else if (line.startsWith("text ")) {
                sendText(line.substring(5));
            }
        } catch (Throwable t) {
            System.err.println("cmd error: " + t);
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

    private static void runTcpServer(int port, final String requiredToken) throws Exception {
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
                    if (!constantTimeEquals(candidate, requiredToken)) {
                        pw.println("ERR UNAUTHENTICATED");
                        return;
                    }
                    pw.println("OK");

                    String line;
                    while ((line = br.readLine()) != null) {
                        handleLine(line);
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
            for (int i = 2; i < args.length - 1; i++) {
                if ("--token".equals(args[i])) {
                    token = args[i + 1].trim();
                } else if ("--token-file".equals(args[i])) {
                    token = readTokenFile(args[i + 1]);
                }
            }
            runTcpServer(port, token);
            return;
        }

        System.out.println("READY");
        System.out.flush();
        BufferedReader reader = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = reader.readLine()) != null) {
            handleLine(line);
        }
    }
}
