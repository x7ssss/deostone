package io.deostone.modern.hud;

import com.mojang.blaze3d.platform.InputConstants;
import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.ui.Theme;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;

import java.util.Locale;

/**
 * Zero-allocation PvP Keystrokes overlay with dynamic bindings, modular rows, fade delay, and RGB chroma.
 */
public final class KeystrokesOverlay {
    public static final int WIDTH = 76;
    public static final int DEFAULT_HEIGHT = 88;
    public static final String[] COLOR_MODES = {"Theme Accent", "Static Chroma", "Wave Chroma", "White"};

    private static final int KEY_IDLE = 0xFF18181B;
    private static final int CPS_BUF_LEN = 64;
    private static final long[] LMB_TIMESTAMPS = new long[CPS_BUF_LEN];
    private static final long[] RMB_TIMESTAMPS = new long[CPS_BUF_LEN];
    private static final boolean[] MOUSE_DOWN = new boolean[16];
    private static int lmbHead = 0;
    private static int rmbHead = 0;

    private static final int KEY_UP = 0;
    private static final int KEY_LEFT = 1;
    private static final int KEY_DOWN = 2;
    private static final int KEY_RIGHT = 3;
    private static final int KEY_LMB = 4;
    private static final int KEY_RMB = 5;
    private static final int KEY_SPACE = 6;
    private static final int KEY_SNEAK = 7;

    private final float[] keyGlow = new float[8];
    private long lastFrameNs = 0L;

    private final StringBuilder cpsBuf = new StringBuilder(12);
    private int cachedLmbCps = -1;
    private int cachedRmbCps = -1;
    private String cachedLmbText = "0 CPS";
    private String cachedRmbText = "0 CPS";

    public static void onMouseButton(int button, boolean pressed, boolean inGame) {
        if (button >= 0 && button < MOUSE_DOWN.length) {
            MOUSE_DOWN[button] = pressed;
        }
        if (pressed && inGame) {
            recordMouseClick(button);
        }
    }

    public static boolean isMouseDown(int button) {
        return button >= 0 && button < MOUSE_DOWN.length && MOUSE_DOWN[button];
    }

    public static void recordMouseClick(int button) {
        long now = System.currentTimeMillis();
        if (button == InputConstants.MOUSE_BUTTON_LEFT) {
            LMB_TIMESTAMPS[lmbHead++ & (CPS_BUF_LEN - 1)] = now;
        } else if (button == InputConstants.MOUSE_BUTTON_RIGHT) {
            RMB_TIMESTAMPS[rmbHead++ & (CPS_BUF_LEN - 1)] = now;
        }
    }

    public static int heightFor(ProfileConfig.ModuleState state) {
        if (state == null) {
            return DEFAULT_HEIGHT;
        }
        int h = 46; // Row 1 (Up) + Row 2 (Left/Down/Right)
        if (state.keystrokesShowMouse) {
            h += 24;
        }
        if (state.keystrokesShowSpace) {
            h += 18;
        }
        if (state.keystrokesShowSneak) {
            h += 18;
        }
        return h;
    }

    public void render(
            GuiGraphicsExtractor g,
            Minecraft mc,
            ProfileConfig config,
            ProfileConfig.ModuleState state,
            int x,
            int y,
            float alpha,
            boolean editorPreview,
            boolean settingsPreview
    ) {
        Font font = mc.font;
        long nowMs = System.currentTimeMillis();
        long nowNs = System.nanoTime();
        float dtMs = lastFrameNs == 0L ? 16.0f : Math.min(100.0f, (nowNs - lastFrameNs) / 1_000_000.0f);
        lastFrameNs = nowNs;

        boolean useArrows = state != null && state.keystrokesArrows;
        boolean showMouse = state == null || state.keystrokesShowMouse;
        boolean showCps = state == null || state.keystrokesShowCps;
        boolean showSpace = state == null || state.keystrokesShowSpace;
        boolean showSneak = state != null && state.keystrokesShowSneak;
        int fadeMs = state != null ? Math.max(0, Math.min(300, state.keystrokesFadeMs)) : 75;
        String colorMode = state != null && state.keystrokesColorMode != null ? state.keystrokesColorMode : "Theme Accent";
        boolean hideBg = state != null && state.hideBackground;

        boolean wDown;
        boolean aDown;
        boolean sDown;
        boolean dDown;
        boolean lmbDown;
        boolean rmbDown;
        boolean spaceDown;
        boolean sneakDown;

        if (settingsPreview) {
            long phase = nowMs % 1800L;
            wDown = true;
            aDown = phase >= 450L && phase < 900L;
            sDown = false;
            dDown = phase >= 1100L && phase < 1550L;
            lmbDown = (nowMs % 500L) < 150L;
            rmbDown = false;
            spaceDown = phase >= 900L && phase < 1300L;
            sneakDown = phase >= 1350L;
        } else if (editorPreview) {
            wDown = false;
            aDown = false;
            sDown = false;
            dDown = false;
            lmbDown = false;
            rmbDown = false;
            spaceDown = false;
            sneakDown = false;
        } else {
            wDown = mc.options.keyUp.isDown();
            aDown = mc.options.keyLeft.isDown();
            sDown = mc.options.keyDown.isDown();
            dDown = mc.options.keyRight.isDown();
            lmbDown = mc.options.keyAttack.isDown();
            rmbDown = mc.options.keyUse.isDown();
            spaceDown = mc.options.keyJump.isDown();
            sneakDown = mc.options.keyShift.isDown();
        }

        stepGlow(KEY_UP, wDown, fadeMs, dtMs);
        stepGlow(KEY_LEFT, aDown, fadeMs, dtMs);
        stepGlow(KEY_DOWN, sDown, fadeMs, dtMs);
        stepGlow(KEY_RIGHT, dDown, fadeMs, dtMs);
        stepGlow(KEY_LMB, lmbDown, fadeMs, dtMs);
        stepGlow(KEY_RMB, rmbDown, fadeMs, dtMs);
        stepGlow(KEY_SPACE, spaceDown, fadeMs, dtMs);
        stepGlow(KEY_SNEAK, sneakDown, fadeMs, dtMs);

        String upLabel = useArrows ? "^" : formatKeyLabel(mc.options.keyUp, font, 20);
        String leftLabel = useArrows ? "<" : formatKeyLabel(mc.options.keyLeft, font, 20);
        String downLabel = useArrows ? "v" : formatKeyLabel(mc.options.keyDown, font, 20);
        String rightLabel = useArrows ? ">" : formatKeyLabel(mc.options.keyRight, font, 20);
        String sneakLabel = formatKeyLabel(mc.options.keyShift, font, 68);

        // Row 1: Up
        drawKeyBox(g, font, x + 26, y, 24, 22, upLabel, keyGlow[KEY_UP],
                resolveAccent(colorMode, config, nowMs, 26, 0), colorMode, hideBg, alpha);

        // Row 2: Left, Down, Right
        drawKeyBox(g, font, x, y + 24, 24, 22, leftLabel, keyGlow[KEY_LEFT],
                resolveAccent(colorMode, config, nowMs, 0, 24), colorMode, hideBg, alpha);
        drawKeyBox(g, font, x + 26, y + 24, 24, 22, downLabel, keyGlow[KEY_DOWN],
                resolveAccent(colorMode, config, nowMs, 26, 24), colorMode, hideBg, alpha);
        drawKeyBox(g, font, x + 52, y + 24, 24, 22, rightLabel, keyGlow[KEY_RIGHT],
                resolveAccent(colorMode, config, nowMs, 52, 24), colorMode, hideBg, alpha);

        int curY = y + 48;

        // Optional Mouse Row: LMB / RMB with optional live CPS
        if (showMouse) {
            int lmbCps = settingsPreview ? 12 : countCps(LMB_TIMESTAMPS, nowMs);
            int rmbCps = settingsPreview ? 4 : countCps(RMB_TIMESTAMPS, nowMs);
            String lmbCpsText = showCps ? formatLmbCps(lmbCps) : null;
            String rmbCpsText = showCps ? formatRmbCps(rmbCps) : null;
            int relY = curY - y;
            drawMouseBox(g, font, x, curY, 37, 22, "LMB", lmbCpsText, keyGlow[KEY_LMB],
                    resolveAccent(colorMode, config, nowMs, 0, relY), colorMode, hideBg, alpha);
            drawMouseBox(g, font, x + 39, curY, 37, 22, "RMB", rmbCpsText, keyGlow[KEY_RMB],
                    resolveAccent(colorMode, config, nowMs, 39, relY), colorMode, hideBg, alpha);
            curY += 24;
        }

        // Optional Spacebar Row
        if (showSpace) {
            drawSpaceBox(g, x, curY, WIDTH, 16, keyGlow[KEY_SPACE],
                    resolveAccent(colorMode, config, nowMs, 18, curY - y), colorMode, hideBg, alpha);
            curY += 18;
        }

        // Optional Sneak Row
        if (showSneak) {
            drawKeyBox(g, font, x, curY, WIDTH, 16, sneakLabel, keyGlow[KEY_SNEAK],
                    resolveAccent(colorMode, config, nowMs, 18, curY - y), colorMode, hideBg, alpha);
        }
    }

    private void stepGlow(int idx, boolean down, int fadeMs, float dtMs) {
        if (down) {
            keyGlow[idx] = 1.0f;
        } else if (fadeMs <= 0) {
            keyGlow[idx] = 0.0f;
        } else {
            keyGlow[idx] = Math.max(0.0f, keyGlow[idx] - (dtMs / fadeMs));
        }
    }

    private static int resolveAccent(String colorMode, ProfileConfig config, long nowMs, int relX, int relY) {
        return switch (colorMode) {
            case "Static Chroma" -> Theme.chromaColor(nowMs, 0.0f);
            case "Wave Chroma" -> Theme.chromaColor(nowMs, (relX + relY) * 0.0045f);
            case "White" -> 0xFFFFFFFF;
            default -> Theme.accent(config);
        };
    }

    private static boolean isChromaMode(String colorMode) {
        return "Static Chroma".equals(colorMode) || "Wave Chroma".equals(colorMode);
    }

    private static void drawKeyBox(
            GuiGraphicsExtractor g,
            Font font,
            int x,
            int y,
            int w,
            int h,
            String label,
            float glow,
            int activeColor,
            String colorMode,
            boolean hideBg,
            float alpha
    ) {
        boolean chroma = isChromaMode(colorMode);
        if (hideBg) {
            int idleText = chroma ? activeColor : ("White".equals(colorMode) ? 0xFFB0B0B6 : Theme.TEXT_PRIMARY);
            int pressedText = chroma ? 0xFFFFFFFF : activeColor;
            int textCol = Theme.lerpColor(idleText, pressedText, glow);
            g.centeredText(font, label, x + w / 2, y + (h - 8) / 2, Theme.withAlpha(textCol, alpha));
            return;
        }

        int bg = Theme.lerpColor(KEY_IDLE, activeColor, glow);
        int idleBorder = chroma ? Theme.lerpColor(Theme.BORDER, activeColor, 0.35f) : Theme.BORDER;
        int border = Theme.lerpColor(idleBorder, activeColor, glow);
        Theme.drawBorderedRect(g, x, y, w, h, Theme.withAlpha(bg, alpha), Theme.withAlpha(border, alpha));

        int textCol;
        if (glow > 0.45f) {
            textCol = Theme.contrastText(bg);
        } else {
            textCol = chroma ? activeColor : Theme.TEXT_PRIMARY;
        }
        g.centeredText(font, label, x + w / 2, y + (h - 8) / 2, Theme.withAlpha(textCol, alpha));
    }

    private static void drawMouseBox(
            GuiGraphicsExtractor g,
            Font font,
            int x,
            int y,
            int w,
            int h,
            String label,
            String cpsText,
            float glow,
            int activeColor,
            String colorMode,
            boolean hideBg,
            float alpha
    ) {
        boolean chroma = isChromaMode(colorMode);
        int labelY = cpsText != null ? y + 3 : y + (h - 8) / 2;

        if (hideBg) {
            int idleText = chroma ? activeColor : ("White".equals(colorMode) ? 0xFFB0B0B6 : Theme.TEXT_PRIMARY);
            int pressedText = chroma ? 0xFFFFFFFF : activeColor;
            int labelCol = Theme.lerpColor(idleText, pressedText, glow);
            g.centeredText(font, label, x + w / 2, labelY, Theme.withAlpha(labelCol, alpha));
            if (cpsText != null) {
                int cpsIdle = chroma ? Theme.lerpColor(Theme.TEXT_SECONDARY, activeColor, 0.65f) : Theme.TEXT_SECONDARY;
                int cpsCol = Theme.lerpColor(cpsIdle, pressedText, glow);
                g.centeredText(font, cpsText, x + w / 2, y + 12, Theme.withAlpha(cpsCol, alpha));
            }
            return;
        }

        int bg = Theme.lerpColor(KEY_IDLE, activeColor, glow);
        int idleBorder = chroma ? Theme.lerpColor(Theme.BORDER, activeColor, 0.35f) : Theme.BORDER;
        int border = Theme.lerpColor(idleBorder, activeColor, glow);
        Theme.drawBorderedRect(g, x, y, w, h, Theme.withAlpha(bg, alpha), Theme.withAlpha(border, alpha));

        int labelCol = glow > 0.45f ? Theme.contrastText(bg) : (chroma ? activeColor : Theme.TEXT_PRIMARY);
        g.centeredText(font, label, x + w / 2, labelY, Theme.withAlpha(labelCol, alpha));

        if (cpsText != null) {
            int cpsCol = glow > 0.45f
                    ? Theme.contrastText(bg)
                    : (chroma ? Theme.lerpColor(Theme.TEXT_SECONDARY, activeColor, 0.65f) : Theme.TEXT_SECONDARY);
            g.centeredText(font, cpsText, x + w / 2, y + 12, Theme.withAlpha(cpsCol, alpha));
        }
    }

    private static void drawSpaceBox(
            GuiGraphicsExtractor g,
            int x,
            int y,
            int w,
            int h,
            float glow,
            int activeColor,
            String colorMode,
            boolean hideBg,
            float alpha
    ) {
        boolean chroma = isChromaMode(colorMode);
        int barW = 28;
        int barX = x + (w - barW) / 2;
        int barY = y + h / 2;

        if (hideBg) {
            int idleBar = chroma ? activeColor : ("White".equals(colorMode) ? 0xFFB0B0B6 : Theme.TEXT_PRIMARY);
            int pressedBar = chroma ? 0xFFFFFFFF : activeColor;
            int barColor = Theme.withAlpha(Theme.lerpColor(idleBar, pressedBar, glow), alpha);
            g.fill(barX, barY, barX + barW, barY + 1, barColor);
            return;
        }

        int bg = Theme.lerpColor(KEY_IDLE, activeColor, glow);
        int idleBorder = chroma ? Theme.lerpColor(Theme.BORDER, activeColor, 0.35f) : Theme.BORDER;
        int border = Theme.lerpColor(idleBorder, activeColor, glow);
        Theme.drawBorderedRect(g, x, y, w, h, Theme.withAlpha(bg, alpha), Theme.withAlpha(border, alpha));

        int idleBar = chroma ? activeColor : Theme.TEXT_SECONDARY;
        int barCol = glow > 0.45f ? Theme.contrastText(bg) : Theme.lerpColor(idleBar, Theme.TEXT_PRIMARY, glow);
        g.fill(barX, barY, barX + barW, barY + 1, Theme.withAlpha(barCol, alpha));
    }

    private static String formatKeyLabel(KeyMapping mapping, Font font, int maxWidth) {
        if (mapping == null) {
            return "?";
        }
        String raw = mapping.getTranslatedKeyMessage().getString();
        if (raw == null || raw.isBlank() || "Not Bound".equalsIgnoreCase(raw)) {
            return "?";
        }
        String trimmed = raw.trim();
        String normalized = switch (trimmed.toLowerCase(Locale.ROOT)) {
            case "left shift" -> "LSHIFT";
            case "right shift" -> "RSHIFT";
            case "left control" -> "LCTRL";
            case "right control" -> "RCTRL";
            case "left alt" -> "LALT";
            case "right alt" -> "RALT";
            case "caps lock" -> "CAPS";
            case "space" -> "SPACE";
            case "up arrow" -> "UP";
            case "down arrow" -> "DOWN";
            case "left arrow" -> "LEFT";
            case "right arrow" -> "RIGHT";
            case "left button" -> "LMB";
            case "right button" -> "RMB";
            case "middle button" -> "MMB";
            default -> trimmed.length() <= 3 ? trimmed.toUpperCase(Locale.ROOT) : trimmed;
        };
        return font.plainSubstrByWidth(normalized, maxWidth);
    }

    private static int countCps(long[] buf, long now) {
        int count = 0;
        for (int i = 0; i < CPS_BUF_LEN; i++) {
            long t = buf[i];
            if (t > 0L && (now - t) <= 1000L) {
                count++;
            }
        }
        return count;
    }

    private String formatLmbCps(int cps) {
        if (cps != cachedLmbCps) {
            cachedLmbCps = cps;
            cpsBuf.setLength(0);
            cpsBuf.append(cps).append(" CPS");
            cachedLmbText = cpsBuf.toString();
        }
        return cachedLmbText;
    }

    private String formatRmbCps(int cps) {
        if (cps != cachedRmbCps) {
            cachedRmbCps = cps;
            cpsBuf.setLength(0);
            cpsBuf.append(cps).append(" CPS");
            cachedRmbText = cpsBuf.toString();
        }
        return cachedRmbText;
    }
}
