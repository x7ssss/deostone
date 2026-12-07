package io.deostone.client.hud;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiElement;
import net.minecraft.client.network.PlayerInfo;
import net.minecraft.client.network.handler.ClientPlayNetworkHandler;
import net.minecraft.client.render.Window;
import net.minecraft.client.render.platform.GlStateManager;
import net.minecraft.util.math.MathHelper;

/**
 * Zero-allocation dirty-flag top-left HUD telemetry overlay.
 * Updates FPS at 4 Hz, CPS on click/expiry, Ping on change, and XYZ only on block change.
 * Never calls {@code String.format()} per frame.
 */
public final class HudTelemetryRenderer {
    private static final int RING_CAP = 64;
    private static final long ONE_SECOND_NS = 1_000_000_000L;
    private static final long FOUR_HZ_MS = 250L;

    private static final int COL_BG = 0xB8111113;
    private static final int COL_BORDER = 0xFF27272A;
    private static final int COL_TEXT = 0xFFEAEAEA;

    private final long[] lmbTimes = new long[RING_CAP];
    private int lmbHead = 0;
    private int lmbCount = 0;

    private final long[] rmbTimes = new long[RING_CAP];
    private int rmbHead = 0;
    private int rmbCount = 0;

    private final StringBuilder line1Builder = new StringBuilder(64);
    private final StringBuilder line2Builder = new StringBuilder(48);

    private int cachedFps = -1;
    private int cachedLmbCps = -1;
    private int cachedRmbCps = -1;
    private int cachedPing = Integer.MIN_VALUE;
    private int cachedX = Integer.MIN_VALUE;
    private int cachedY = Integer.MIN_VALUE;
    private int cachedZ = Integer.MIN_VALUE;
    private boolean cachedShowFps = true;
    private boolean cachedShowCps = true;
    private boolean cachedShowPing = true;
    private boolean cachedShowCoords = true;

    private long last4HzMs = 0L;
    private boolean dirty = true;

    private String cachedLine1 = "";
    private String cachedLine2 = "";
    private int cachedWidth = 0;

    public void onLeftClick() {
        lmbTimes[lmbHead] = System.nanoTime();
        lmbHead = (lmbHead + 1) % RING_CAP;
        if (lmbCount < RING_CAP) {
            lmbCount++;
        }
        dirty = true;
    }

    public void onRightClick() {
        rmbTimes[rmbHead] = System.nanoTime();
        rmbHead = (rmbHead + 1) % RING_CAP;
        if (rmbCount < RING_CAP) {
            rmbCount++;
        }
        dirty = true;
    }

    public int currentLmbCps() {
        return countRecent(lmbTimes, lmbCount, System.nanoTime());
    }

    public int currentRmbCps() {
        return countRecent(rmbTimes, rmbCount, System.nanoTime());
    }

    public void render(Minecraft mc, Window window) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.hudTelemetry || mc.player == null || mc.textRenderer == null) {
            return;
        }

        long nowMs = System.currentTimeMillis();
        long nowNs = System.nanoTime();

        if (nowMs - last4HzMs >= FOUR_HZ_MS) {
            last4HzMs = nowMs;

            int fps = Minecraft.getCurrentFps();
            if (fps != cachedFps) {
                cachedFps = fps;
                dirty = true;
            }

            int ping = readPing(mc);
            if (ping != cachedPing) {
                cachedPing = ping;
                dirty = true;
            }
        }

        int lmb = countRecent(lmbTimes, lmbCount, nowNs);
        int rmb = countRecent(rmbTimes, rmbCount, nowNs);
        if (lmb != cachedLmbCps || rmb != cachedRmbCps) {
            cachedLmbCps = lmb;
            cachedRmbCps = rmb;
            dirty = true;
        }

        int bx = MathHelper.floor(mc.player.x);
        int by = MathHelper.floor(mc.player.y);
        int bz = MathHelper.floor(mc.player.z);
        if (bx != cachedX || by != cachedY || bz != cachedZ) {
            cachedX = bx;
            cachedY = by;
            cachedZ = bz;
            dirty = true;
        }

        if (profile.telemetryShowFps != cachedShowFps
                || profile.telemetryShowCps != cachedShowCps
                || profile.telemetryShowPing != cachedShowPing
                || profile.telemetryShowCoords != cachedShowCoords) {
            cachedShowFps = profile.telemetryShowFps;
            cachedShowCps = profile.telemetryShowCps;
            cachedShowPing = profile.telemetryShowPing;
            cachedShowCoords = profile.telemetryShowCoords;
            dirty = true;
        }

        if (dirty) {
            rebuildStrings(mc, profile);
            dirty = false;
        }

        boolean hasLine1 = !cachedLine1.isEmpty();
        boolean hasLine2 = !cachedLine2.isEmpty();
        if (!hasLine1 && !hasLine2) {
            return;
        }

        int boxW = cachedWidth + 10;
        int boxH = (hasLine1 && hasLine2) ? 24 : 14;
        float scale = HudScale.widgetScale(mc, window);
        int effW = Math.round(boxW * scale);
        int effH = Math.round(boxH * scale);
        int scaledW = (int) window.getScaledWidth();
        int scaledH = (int) window.getScaledHeight();

        int x = Math.max(2, Math.min(Math.round(profile.telemetryAnchorX * (float) scaledW), Math.max(2, scaledW - effW - 2)));
        int y = Math.max(2, Math.min(Math.round(profile.telemetryAnchorY * (float) scaledH), Math.max(2, scaledH - effH - 2)));

        drawBox(mc, x, y, boxW, boxH, scale, cachedLine1, cachedLine2, false);
    }

    public int[] measureAndRenderPreview(Minecraft mc, Window window, int x, int y, boolean selected) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (mc.player != null) {
            if (dirty
                    || profile.telemetryShowFps != cachedShowFps
                    || profile.telemetryShowCps != cachedShowCps
                    || profile.telemetryShowPing != cachedShowPing
                    || profile.telemetryShowCoords != cachedShowCoords) {
                cachedFps = Math.max(0, Minecraft.getCurrentFps());
                cachedPing = readPing(mc);
                cachedX = MathHelper.floor(mc.player.x);
                cachedY = MathHelper.floor(mc.player.y);
                cachedZ = MathHelper.floor(mc.player.z);
                cachedShowFps = profile.telemetryShowFps;
                cachedShowCps = profile.telemetryShowCps;
                cachedShowPing = profile.telemetryShowPing;
                cachedShowCoords = profile.telemetryShowCoords;
                rebuildStrings(mc, profile);
                dirty = false;
            }
        } else {
            rebuildPreviewFallback(mc, profile);
        }

        String l1 = cachedLine1;
        String l2 = cachedLine2;
        if (l1.isEmpty() && l2.isEmpty()) {
            l1 = "Telemetry HUD (All OFF)";
        }
        int boxW = Math.max(mc.textRenderer.getWidth(l1), mc.textRenderer.getWidth(l2)) + 10;
        int boxH = (!l1.isEmpty() && !l2.isEmpty()) ? 24 : 14;
        float scale = HudScale.widgetScale(mc, window);
        int effW = Math.round(boxW * scale);
        int effH = Math.round(boxH * scale);
        if (x >= -effW && y >= -effH) {
            drawBox(mc, x, y, boxW, boxH, scale, l1, l2, selected);
        }
        return new int[]{effW, effH};
    }

    private static void drawBox(Minecraft mc, int x, int y, int boxW, int boxH, float scale, String l1, String l2, boolean selected) {
        int bg = selected ? 0xD02A1515 : COL_BG;
        int border = selected ? 0xFFC93B3B : COL_BORDER;

        GlStateManager.pushMatrix();
        GlStateManager.translatef((float) x, (float) y, 0.0f);
        if (scale != 1.0f) {
            GlStateManager.scalef(scale, scale, 1.0f);
        }
        GuiElement.fill(0, 0, boxW, boxH, bg);
        GuiElement.fill(0, 0, boxW, 1, border);
        GuiElement.fill(0, boxH - 1, boxW, boxH, border);
        GuiElement.fill(0, 0, 1, boxH, border);
        GuiElement.fill(boxW - 1, 0, boxW, boxH, border);

        if (!l1.isEmpty() && !l2.isEmpty()) {
            mc.textRenderer.drawWithShadow(l1, 5, 4, COL_TEXT);
            mc.textRenderer.drawWithShadow(l2, 5, 14, COL_TEXT);
        } else {
            String single = !l1.isEmpty() ? l1 : l2;
            mc.textRenderer.drawWithShadow(single, 5, 3, COL_TEXT);
        }
        GlStateManager.popMatrix();
    }

    private void rebuildPreviewFallback(Minecraft mc, ProfileConfig profile) {
        cachedFps = 240;
        cachedLmbCps = 0;
        cachedRmbCps = 0;
        cachedPing = 18;
        cachedX = 0;
        cachedY = 64;
        cachedZ = 0;
        rebuildStrings(mc, profile);
    }

    private void rebuildStrings(Minecraft mc, ProfileConfig profile) {
        line1Builder.setLength(0);
        if (profile.telemetryShowFps) {
            line1Builder.append("FPS ").append(Math.max(0, cachedFps));
        }
        if (profile.telemetryShowCps) {
            if (line1Builder.length() > 0) {
                line1Builder.append(" | ");
            }
            line1Builder.append("CPS ").append(Math.max(0, cachedLmbCps)).append('/').append(Math.max(0, cachedRmbCps));
        }
        if (profile.telemetryShowPing && cachedPing >= 0) {
            if (line1Builder.length() > 0) {
                line1Builder.append(" | ");
            }
            line1Builder.append(cachedPing).append("ms");
        }
        cachedLine1 = line1Builder.toString();

        line2Builder.setLength(0);
        if (profile.telemetryShowCoords) {
            line2Builder.append("XYZ ").append(cachedX).append(' ').append(cachedY).append(' ').append(cachedZ);
        }
        cachedLine2 = line2Builder.toString();

        int w1 = cachedLine1.isEmpty() ? 0 : mc.textRenderer.getWidth(cachedLine1);
        int w2 = cachedLine2.isEmpty() ? 0 : mc.textRenderer.getWidth(cachedLine2);
        cachedWidth = Math.max(w1, w2);
    }

    private static int readPing(Minecraft mc) {
        if (mc.player == null) {
            return -1;
        }
        ClientPlayNetworkHandler handler = mc.getNetworkHandler();
        if (handler == null) {
            return -1;
        }
        PlayerInfo info = handler.getOnlinePlayer(mc.player.getUuid());
        return info != null ? info.getPing() : -1;
    }

    private static int countRecent(long[] ring, int count, long nowNs) {
        int hits = 0;
        for (int i = 0; i < count; i++) {
            long ts = ring[i];
            if (ts > 0L && (nowNs - ts) <= ONE_SECOND_NS) {
                hits++;
            }
        }
        return hits;
    }
}
