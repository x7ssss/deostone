package io.deostone.modern.qol;

import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.tooltip.ClientTooltipComponent;
import net.minecraft.resources.Identifier;
import org.joml.Vector2i;

import java.util.List;

/**
 * Tracks tooltip scroll/pan offsets and automatically resets when the tooltip content or screen changes.
 */
public final class TooltipScrollState {
    private static final int SCROLL_STEP_PX = 16;
    private static final int TOP_MARGIN_PX = 4;
    private static final long ACTIVE_WINDOW_MS = 120L;
    private static final long STALE_RESET_MS = 250L;

    private static int offsetX = 0;
    private static int offsetY = 0;

    private static int lastScreenW = 0;
    private static int lastScreenH = 0;
    private static int lastTooltipW = 0;
    private static int lastTooltipH = 0;
    private static long lastRenderMs = 0L;

    private static Screen lastScreen = null;
    private static long lastSignature = 0L;

    private TooltipScrollState() {}

    public static void reset() {
        offsetX = 0;
        offsetY = 0;
    }

    public static void onTooltipRender(
            Screen screen,
            Font font,
            List<ClientTooltipComponent> components,
            Identifier background
    ) {
        long now = System.currentTimeMillis();
        if (screen == null || components == null || components.isEmpty()) {
            reset();
            lastScreen = screen;
            lastSignature = 0L;
            return;
        }
        long signature = computeSignature(font, components, background);
        if (screen != lastScreen
                || now - lastRenderMs > STALE_RESET_MS
                || signature != lastSignature) {
            reset();
            lastScreen = screen;
            lastSignature = signature;
        }
    }

    private static long computeSignature(
            Font font,
            List<ClientTooltipComponent> components,
            Identifier background
    ) {
        long h = 1469598103934665603L;
        h = mix(h, components.size());
        h = mix(h, background != null ? background.hashCode() : 0);
        for (ClientTooltipComponent component : components) {
            if (component == null) {
                h = mix(h, 0);
                continue;
            }
            h = mix(h, System.identityHashCode(component.getClass()));
            if (font != null) {
                h = mix(h, component.getWidth(font));
                h = mix(h, component.getHeight(font));
            }
        }
        return h;
    }

    private static long mix(long hash, int value) {
        hash ^= value;
        hash *= 1099511628211L;
        return hash;
    }

    public static void adjustPosition(
            Vector2i pos,
            int screenW,
            int screenH,
            int tooltipW,
            int tooltipH,
            boolean prioritizeTop
    ) {
        lastScreenW = screenW;
        lastScreenH = screenH;
        lastTooltipW = tooltipW;
        lastTooltipH = tooltipH;
        lastRenderMs = System.currentTimeMillis();

        if (prioritizeTop && pos.y < TOP_MARGIN_PX) {
            pos.y = TOP_MARGIN_PX;
        }

        if (tooltipH + TOP_MARGIN_PX * 2 > screenH) {
            int minOffsetY = (screenH - TOP_MARGIN_PX) - (pos.y + tooltipH);
            int maxOffsetY = Math.max(0, TOP_MARGIN_PX - pos.y);
            if (minOffsetY > maxOffsetY) {
                minOffsetY = maxOffsetY;
            }
            offsetY = Math.max(minOffsetY, Math.min(maxOffsetY, offsetY));
        } else {
            offsetY = 0;
        }

        if (offsetX != 0) {
            int minFinalX = 24 - tooltipW;
            int maxFinalX = Math.max(minFinalX, screenW - 24);
            int clampedX = Math.max(minFinalX, Math.min(maxFinalX, pos.x + offsetX));
            offsetX = clampedX - pos.x;
        }

        pos.add(offsetX, offsetY);
    }

    public static boolean handleScroll(double xOffset, double yOffset, boolean shiftDown) {
        if (System.currentTimeMillis() - lastRenderMs > ACTIVE_WINDOW_MS) {
            return false;
        }
        if (shiftDown) {
            double delta = yOffset != 0.0 ? yOffset : xOffset;
            if (delta != 0.0 && (lastTooltipW + TOP_MARGIN_PX * 2 > lastScreenW || offsetX != 0)) {
                offsetX += (int) Math.round(delta * SCROLL_STEP_PX);
                return true;
            }
            return false;
        }
        if (yOffset != 0.0 && lastTooltipH + TOP_MARGIN_PX * 2 > lastScreenH) {
            offsetY += (int) Math.round(yOffset * SCROLL_STEP_PX);
            return true;
        }
        return false;
    }
}
