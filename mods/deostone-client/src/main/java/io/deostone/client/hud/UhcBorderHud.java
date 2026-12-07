package io.deostone.client.hud;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiElement;
import net.minecraft.client.render.Window;
import net.minecraft.client.render.platform.GlStateManager;
import net.minecraft.world.border.BorderStatus;
import net.minecraft.world.border.WorldBorder;

/**
 * Top-center UHC WorldBorder shrink countdown overlay (auto-hidden when stationary)
 * plus transient Server Compliance notice toast.
 */
public final class UhcBorderHud {
    private static final int COL_BG = 0xB8111113;
    private static final int COL_ACCENT = 0xFFC93B3B;
    private static final int COL_TEXT = 0xFFEAEAEA;

    private final StringBuilder sb = new StringBuilder(48);
    private long lastUpdateMs = 0L;
    private String cachedLabel = null;
    private int cachedWidth = 0;

    public void render(Minecraft mc, Window window) {
        if (mc.textRenderer == null) {
            return;
        }

        ProfileConfig profile = DeostoneClientMod.profile();
        float scale = HudScale.widgetScale(mc, window);
        int scaledW = (int) window.getScaledWidth();
        int y = Math.round(profile.borderAnchorY * (float) window.getScaledHeight());

        if (profile.hudUhcBorder && mc.world != null) {
            WorldBorder border = mc.world.getWorldBorder();
            if (border != null) {
                BorderStatus status = border.getStatus();
                long lerpMs = border.getLerpTime();
                if (status != BorderStatus.STATIONARY && lerpMs > 0L) {
                    long nowMs = System.currentTimeMillis();
                    if (cachedLabel == null || (nowMs - lastUpdateMs) >= 250L) {
                        lastUpdateMs = nowMs;
                        rebuildLabel(mc, border, status, lerpMs);
                    }
                    if (cachedLabel != null) {
                        int boxW = cachedWidth + 12;
                        int effW = Math.round(boxW * scale);
                        int x = Math.round(profile.borderAnchorX * (float) scaledW) - effW / 2;
                        drawBanner(mc, x, y, boxW, scale, cachedLabel, COL_ACCENT);
                        y += Math.round(18 * scale);
                    }
                } else {
                    cachedLabel = null;
                }
            }
        }

        String toast = DeostoneClientMod.compliance().activeToast();
        if (toast != null) {
            int tw = mc.textRenderer.getWidth(toast) + 12;
            int effTw = Math.round(tw * scale);
            int tx = (scaledW - effTw) / 2;
            drawBanner(mc, tx, y, tw, scale, toast, COL_ACCENT);
        }
    }

    public int[] measureAndRenderPreview(Minecraft mc, Window window, int x, int y, boolean selected) {
        String label = cachedLabel != null ? cachedLabel : "Border -> 100 | 04:30";
        int boxW = mc.textRenderer.getWidth(label) + 12;
        int boxH = 15;
        float scale = HudScale.widgetScale(mc, window);
        int effW = Math.round(boxW * scale);
        int effH = Math.round(boxH * scale);
        if (x >= -effW && y >= -effH) {
            drawBanner(mc, x, y, boxW, scale, label, selected ? COL_ACCENT : 0xFF3F3F46);
        }
        return new int[]{effW, effH};
    }

    private void rebuildLabel(Minecraft mc, WorldBorder border, BorderStatus status, long lerpMs) {
        sb.setLength(0);
        sb.append(status == BorderStatus.SHRINKING ? "Border -> " : "Border +> ");
        sb.append(Math.round(border.getSizeLerpTarget())).append(" | ");
        long secs = Math.max(0L, lerpMs / 1000L);
        long mins = secs / 60L;
        long rem = secs % 60L;
        if (mins < 10L) {
            sb.append('0');
        }
        sb.append(mins).append(':');
        if (rem < 10L) {
            sb.append('0');
        }
        sb.append(rem);

        cachedLabel = sb.toString();
        cachedWidth = mc.textRenderer.getWidth(cachedLabel);
    }

    private static void drawBanner(Minecraft mc, int x, int y, int boxW, float scale, String text, int borderCol) {
        int boxH = 15;
        GlStateManager.pushMatrix();
        GlStateManager.translatef((float) x, (float) y, 0.0f);
        if (scale != 1.0f) {
            GlStateManager.scalef(scale, scale, 1.0f);
        }
        GuiElement.fill(0, 0, boxW, boxH, COL_BG);
        GuiElement.fill(0, 0, boxW, 1, borderCol);
        GuiElement.fill(0, boxH - 1, boxW, boxH, borderCol);
        GuiElement.fill(0, 0, 1, boxH, borderCol);
        GuiElement.fill(boxW - 1, 0, boxW, boxH, borderCol);
        mc.textRenderer.drawWithShadow(text, 6, 4, COL_TEXT);
        GlStateManager.popMatrix();
    }
}
