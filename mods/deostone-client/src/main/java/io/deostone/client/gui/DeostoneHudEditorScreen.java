package io.deostone.client.gui;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.render.Window;
import org.lwjgl.input.Keyboard;
import org.lwjgl.input.Mouse;

import java.util.ArrayList;
import java.util.List;

/**
 * Interactive HUD layout editor with full-framerate drag-and-drop, 1px arrow-key nudging,
 * and 4px magnetic alignment guides (#C93B3B) saved atomically to the active profile.
 */
public final class DeostoneHudEditorScreen extends Screen {
    private static final int COL_BACKDROP = 0x70000000;
    private static final int COL_CARD = 0xE018181B;
    private static final int COL_BORDER = 0xFF27272A;
    private static final int COL_ACCENT = 0xFFC93B3B;
    private static final int COL_TEXT = 0xFFEAEAEA;
    private static final int COL_MUTED = 0xFF8E8E93;
    private static final int SNAP_THRESHOLD = 4;

    private enum WidgetKind {
        TELEMETRY,
        COMBAT_STATUS,
        UHC_BORDER,
        KEYSTROKES
    }

    private static final class WidgetSlot {
        final WidgetKind kind;
        final boolean centeredX;
        int x;
        int y;
        int w;
        int h;

        WidgetSlot(WidgetKind kind, boolean centeredX, int x, int y, int w, int h) {
            this.kind = kind;
            this.centeredX = centeredX;
            this.x = x;
            this.y = y;
            this.w = w;
            this.h = h;
        }
    }

    private final Screen parentScreen;
    private final List<WidgetSlot> widgets = new ArrayList<>();
    private WidgetSlot selected = null;
    private boolean dragging = false;
    private int dragOffsetX = 0;
    private int dragOffsetY = 0;

    private int activeGuideX = -1;
    private int activeGuideY = -1;

    private int doneX;
    private int doneY;
    private final int doneW = 72;
    private final int doneH = 18;

    public DeostoneHudEditorScreen(Screen parentScreen) {
        this.parentScreen = parentScreen;
    }

    @Override
    public void init() {
        Keyboard.enableRepeatEvents(true);
        widgets.clear();
        ProfileConfig profile = DeostoneClientMod.profile();
        Window window = new Window(this.minecraft);

        if (profile.hudTelemetry) {
            int[] sz = DeostoneClientMod.telemetry().measureAndRenderPreview(this.minecraft, window, -500, -500, false);
            int w = sz[0];
            int h = sz[1];
            int x = clamp(Math.round(profile.telemetryAnchorX * this.width), 2, Math.max(2, this.width - w - 2));
            int y = clamp(Math.round(profile.telemetryAnchorY * this.height), 2, Math.max(2, this.height - h - 2));
            widgets.add(new WidgetSlot(WidgetKind.TELEMETRY, false, x, y, w, h));
        }

        if (profile.hudCombatStatus) {
            int[] sz = DeostoneClientMod.combatStatus().measureAndRenderPreview(this.minecraft, window, -500, -500, false);
            int w = sz[0];
            int h = sz[1];
            int x = clamp(Math.round(profile.combatAnchorX * this.width), 2, Math.max(2, this.width - w - 2));
            int y = clamp(Math.round(profile.combatAnchorY * this.height), 2, Math.max(2, this.height - h - 2));
            widgets.add(new WidgetSlot(WidgetKind.COMBAT_STATUS, false, x, y, w, h));
        }

        if (profile.hudUhcBorder) {
            int[] sz = DeostoneClientMod.uhcBorderHud().measureAndRenderPreview(this.minecraft, window, -500, -500, false);
            int w = sz[0];
            int h = sz[1];
            int x = clamp(Math.round(profile.borderAnchorX * this.width) - w / 2, 2, Math.max(2, this.width - w - 2));
            int y = clamp(Math.round(profile.borderAnchorY * this.height), 2, Math.max(2, this.height - h - 2));
            widgets.add(new WidgetSlot(WidgetKind.UHC_BORDER, true, x, y, w, h));
        }

        if (profile.hudKeystrokes) {
            int[] sz = DeostoneClientMod.keystrokes().measureAndRenderPreview(this.minecraft, window, -500, -500, false);
            int w = sz[0];
            int h = sz[1];
            int x = clamp(Math.round(profile.keystrokesAnchorX * this.width), 2, Math.max(2, this.width - w - 2));
            int y = clamp(Math.round(profile.keystrokesAnchorY * this.height), 2, Math.max(2, this.height - h - 2));
            widgets.add(new WidgetSlot(WidgetKind.KEYSTROKES, false, x, y, w, h));
        }

        if (!widgets.isEmpty() && selected == null) {
            selected = widgets.get(0);
        }

        this.doneX = (this.width - doneW) / 2;
        this.doneY = this.height - 24;
    }

    @Override
    public void removed() {
        Keyboard.enableRepeatEvents(false);
        commitAnchorsAndSave();
    }

    @Override
    public boolean shouldPauseGame() {
        return false;
    }

    @Override
    public void render(int mouseX, int mouseY, float tickDelta) {
        // Update drag every rendered frame (full 700+ FPS instead of 20 TPS mouseDragged)
        if (dragging && selected != null) {
            if (Mouse.isButtonDown(0)) {
                snapAndPlace(selected, mouseX - dragOffsetX, mouseY - dragOffsetY);
            } else {
                dragging = false;
                activeGuideX = -1;
                activeGuideY = -1;
                commitAnchorsAndSave();
            }
        }

        fill(0, 0, this.width, this.height, COL_BACKDROP);

        // Subtle screen-center crosshairs in the background while editing
        int centerX = this.width / 2;
        int centerY = this.height / 2;
        fill(centerX, 0, centerX + 1, this.height, 0x28EAEAEA);
        fill(0, centerY, this.width, centerY + 1, 0x28EAEAEA);

        Window window = new Window(this.minecraft);
        for (WidgetSlot slot : widgets) {
            boolean isSel = slot == selected;
            int[] size;
            switch (slot.kind) {
                case TELEMETRY -> size = DeostoneClientMod.telemetry().measureAndRenderPreview(this.minecraft, window, slot.x, slot.y, isSel);
                case COMBAT_STATUS -> size = DeostoneClientMod.combatStatus().measureAndRenderPreview(this.minecraft, window, slot.x, slot.y, isSel);
                case UHC_BORDER -> size = DeostoneClientMod.uhcBorderHud().measureAndRenderPreview(this.minecraft, window, slot.x, slot.y, isSel);
                case KEYSTROKES -> size = DeostoneClientMod.keystrokes().measureAndRenderPreview(this.minecraft, window, slot.x, slot.y, isSel);
                default -> size = new int[]{slot.w, slot.h};
            }
            slot.w = size[0];
            slot.h = size[1];
        }

        // Active 1px magnetic alignment guides (#C93B3B)
        if (activeGuideX >= 0) {
            fill(activeGuideX, 0, activeGuideX + 1, this.height, COL_ACCENT);
        }
        if (activeGuideY >= 0) {
            fill(0, activeGuideY, this.width, activeGuideY + 1, COL_ACCENT);
        }

        // Compact hint bar + Back button fade to near-transparent (~15% alpha) while dragging
        int chromeCardBg = dragging ? 0x2618181B : COL_CARD;
        int chromeBorder = dragging ? 0x2627272A : COL_BORDER;
        int chromeMuted = dragging ? 0x268E8E93 : COL_MUTED;
        int chromeText = dragging ? 0x26EAEAEA : COL_TEXT;

        String hint = widgets.isEmpty()
                ? "Enable HUD widgets in ClickGUI to edit positions"
                : "Drag widgets | Arrow keys: 1px nudge | Esc: Save & Close";
        int hintW = Math.min(this.width - 16, this.textRenderer.getWidth(hint) + 16);
        int hintX = (this.width - hintW) / 2;
        int hintY = this.doneY - 22;
        drawBorderedRect(hintX, hintY, hintW, 16, chromeCardBg, chromeBorder);
        String trimmedHint = this.textRenderer.trim(hint, hintW - 12);
        int thw = this.textRenderer.getWidth(trimmedHint);
        this.textRenderer.drawWithShadow(trimmedHint, hintX + (hintW - thw) / 2, hintY + 4, chromeMuted);

        boolean hoverDone = !dragging && mouseX >= doneX && mouseX < doneX + doneW && mouseY >= doneY && mouseY < doneY + doneH;
        int doneBorder = dragging ? 0x2627272A : (hoverDone ? COL_ACCENT : COL_BORDER);
        drawBorderedRect(doneX, doneY, doneW, doneH, chromeCardBg, doneBorder);
        String doneLabel = "Back";
        int dw = this.textRenderer.getWidth(doneLabel);
        this.textRenderer.drawWithShadow(doneLabel, doneX + (doneW - dw) / 2, doneY + 5, chromeText);
    }

    @Override
    protected void mouseClicked(int mouseX, int mouseY, int button) {
        if (button != 0) {
            return;
        }
        if (mouseX >= doneX && mouseX < doneX + doneW && mouseY >= doneY && mouseY < doneY + doneH) {
            commitAnchorsAndSave();
            this.minecraft.openScreen(parentScreen);
            return;
        }
        for (int i = widgets.size() - 1; i >= 0; i--) {
            WidgetSlot slot = widgets.get(i);
            if (mouseX >= slot.x && mouseX < slot.x + slot.w && mouseY >= slot.y && mouseY < slot.y + slot.h) {
                selected = slot;
                dragging = true;
                dragOffsetX = mouseX - slot.x;
                dragOffsetY = mouseY - slot.y;
                updateGuidesForExactAlignment(slot);
                return;
            }
        }
        selected = null;
        dragging = false;
        activeGuideX = -1;
        activeGuideY = -1;
    }

    @Override
    protected void mouseDragged(int mouseX, int mouseY, int button, long timeSinceLastClick) {
        // Intentionally left as a no-op: drag positions update per frame inside render()
        // so movement runs at full render FPS rather than Minecraft's 20 TPS tick loop.
    }

    @Override
    protected void mouseReleased(int mouseX, int mouseY, int button) {
        if (button == 0 && dragging) {
            dragging = false;
            activeGuideX = -1;
            activeGuideY = -1;
            commitAnchorsAndSave();
        }
    }

    @Override
    protected void keyPressed(char chr, int key) {
        if (key == Keyboard.KEY_ESCAPE) {
            commitAnchorsAndSave();
            this.minecraft.openScreen(parentScreen);
            return;
        }
        if (selected == null) {
            return;
        }
        int dx = 0;
        int dy = 0;
        if (key == Keyboard.KEY_LEFT) {
            dx = -1;
        } else if (key == Keyboard.KEY_RIGHT) {
            dx = 1;
        } else if (key == Keyboard.KEY_UP) {
            dy = -1;
        } else if (key == Keyboard.KEY_DOWN) {
            dy = 1;
        }
        if (dx != 0 || dy != 0) {
            selected.x = clamp(selected.x + dx, 2, Math.max(2, this.width - selected.w - 2));
            selected.y = clamp(selected.y + dy, 2, Math.max(2, this.height - selected.h - 2));
            updateGuidesForExactAlignment(selected);
            commitAnchorsAndSave();
        }
    }

    private void snapAndPlace(WidgetSlot target, int rawX, int rawY) {
        int clampedX = clamp(rawX, 2, Math.max(2, this.width - target.w - 2));
        int clampedY = clamp(rawY, 2, Math.max(2, this.height - target.h - 2));

        int bestDistX = SNAP_THRESHOLD + 1;
        int snappedX = clampedX;
        int guideX = -1;

        int screenCx = this.width / 2;
        int wCx = clampedX + target.w / 2;
        int centerDx = Math.abs(wCx - screenCx);
        if (centerDx <= SNAP_THRESHOLD) {
            bestDistX = centerDx;
            snappedX = screenCx - target.w / 2;
            guideX = screenCx;
        }

        int bestDistY = SNAP_THRESHOLD + 1;
        int snappedY = clampedY;
        int guideY = -1;

        int screenCy = this.height / 2;
        int wCy = clampedY + target.h / 2;
        int centerDy = Math.abs(wCy - screenCy);
        if (centerDy <= SNAP_THRESHOLD) {
            bestDistY = centerDy;
            snappedY = screenCy - target.h / 2;
            guideY = screenCy;
        }

        for (WidgetSlot other : widgets) {
            if (other == target) {
                continue;
            }
            int[] targetXAnchors = {clampedX, clampedX + target.w, clampedX + target.w / 2};
            int[] otherXAnchors = {other.x, other.x + other.w, other.x + other.w / 2};
            for (int ti = 0; ti < 3; ti++) {
                for (int oi = 0; oi < 3; oi++) {
                    if ((ti == 2) ^ (oi == 2)) {
                        continue;
                    }
                    int dist = Math.abs(targetXAnchors[ti] - otherXAnchors[oi]);
                    if (dist < bestDistX) {
                        bestDistX = dist;
                        guideX = otherXAnchors[oi];
                        snappedX = otherXAnchors[oi] - (targetXAnchors[ti] - clampedX);
                    }
                }
            }

            int[] targetYAnchors = {clampedY, clampedY + target.h, clampedY + target.h / 2};
            int[] otherYAnchors = {other.y, other.y + other.h, other.y + other.h / 2};
            for (int ti = 0; ti < 3; ti++) {
                for (int oi = 0; oi < 3; oi++) {
                    if ((ti == 2) ^ (oi == 2)) {
                        continue;
                    }
                    int dist = Math.abs(targetYAnchors[ti] - otherYAnchors[oi]);
                    if (dist < bestDistY) {
                        bestDistY = dist;
                        guideY = otherYAnchors[oi];
                        snappedY = otherYAnchors[oi] - (targetYAnchors[ti] - clampedY);
                    }
                }
            }
        }

        target.x = clamp(snappedX, 2, Math.max(2, this.width - target.w - 2));
        target.y = clamp(snappedY, 2, Math.max(2, this.height - target.h - 2));
        this.activeGuideX = guideX;
        this.activeGuideY = guideY;
    }

    private void updateGuidesForExactAlignment(WidgetSlot target) {
        int gx = -1;
        int gy = -1;
        if (target.x + target.w / 2 == this.width / 2) {
            gx = this.width / 2;
        }
        if (target.y + target.h / 2 == this.height / 2) {
            gy = this.height / 2;
        }
        for (WidgetSlot other : widgets) {
            if (other == target) {
                continue;
            }
            if (target.x == other.x || target.x + target.w == other.x) {
                gx = other.x;
            } else if (target.x == other.x + other.w || target.x + target.w == other.x + other.w) {
                gx = other.x + other.w;
            } else if (target.x + target.w / 2 == other.x + other.w / 2) {
                gx = other.x + other.w / 2;
            }

            if (target.y == other.y || target.y + target.h == other.y) {
                gy = other.y;
            } else if (target.y == other.y + other.h || target.y + target.h == other.y + other.h) {
                gy = other.y + other.h;
            } else if (target.y + target.h / 2 == other.y + other.h / 2) {
                gy = other.y + other.h / 2;
            }
        }
        this.activeGuideX = gx;
        this.activeGuideY = gy;
    }

    private void commitAnchorsAndSave() {
        if (this.width <= 0 || this.height <= 0) {
            return;
        }
        ProfileConfig profile = DeostoneClientMod.profile();
        float sw = (float) this.width;
        float sh = (float) this.height;
        for (WidgetSlot slot : widgets) {
            float ax = slot.centeredX
                    ? ((float) slot.x + (float) slot.w * 0.5f) / sw
                    : (float) slot.x / sw;
            float ay = (float) slot.y / sh;
            switch (slot.kind) {
                case TELEMETRY -> {
                    profile.telemetryAnchorX = ax;
                    profile.telemetryAnchorY = ay;
                }
                case COMBAT_STATUS -> {
                    profile.combatAnchorX = ax;
                    profile.combatAnchorY = ay;
                }
                case UHC_BORDER -> {
                    profile.borderAnchorX = ax;
                    profile.borderAnchorY = ay;
                }
                case KEYSTROKES -> {
                    profile.keystrokesAnchorX = ax;
                    profile.keystrokesAnchorY = ay;
                }
            }
        }
        DeostoneClientMod.profiles().saveActiveProfile();
    }

    private static void drawBorderedRect(int x, int y, int w, int h, int fillCol, int borderCol) {
        fill(x, y, x + w, y + h, fillCol);
        fill(x, y, x + w, y + 1, borderCol);
        fill(x, y + h - 1, x + w, y + h, borderCol);
        fill(x, y, x + 1, y + h, borderCol);
        fill(x + w - 1, y, x + w, y + h, borderCol);
    }

    private static int clamp(int val, int min, int max) {
        if (val < min) {
            return min;
        }
        return Math.min(val, max);
    }
}
