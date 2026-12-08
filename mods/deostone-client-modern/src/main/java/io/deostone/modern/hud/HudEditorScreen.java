package io.deostone.modern.hud;

import com.mojang.blaze3d.platform.InputConstants;
import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import io.deostone.modern.ui.Theme;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.AbstractButton;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.narration.NarrationElementOutput;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.InputWithModifiers;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.sounds.SoundManager;
import net.minecraft.network.chat.Component;

import java.util.ArrayList;
import java.util.List;

/**
 * Native AbstractWidget-based HUD editor with theme-colored snapping guides and drag-fade chrome.
 */
public final class HudEditorScreen extends Screen {
    private static final int SNAP_THRESHOLD = 6;

    private final ModuleRegistry registry;
    private final HudRenderer hudRenderer;
    private final Screen parent;
    private final List<HudElementWidget> hudWidgets = new ArrayList<>();

    private String draggingId = null;
    private Integer snapGuideX = null;
    private Integer snapGuideY = null;

    public HudEditorScreen(ModuleRegistry registry, HudRenderer hudRenderer, Screen parent) {
        super(Component.literal("Deostone HUD Editor"));
        this.registry = registry;
        this.hudRenderer = hudRenderer;
        this.parent = parent;
    }

    private List<DeostoneModule> enabledHudModules() {
        List<DeostoneModule> list = new ArrayList<>();
        for (DeostoneModule mod : registry.all()) {
            if (mod.isHudElement() && mod.isEnabled()) {
                list.add(mod);
            }
        }
        return list;
    }

    private record Rect(int x, int y, int w, int h) {}

    private Rect barRect() {
        int barW = Math.min(240, Math.max(170, width - 16));
        int barX = (width - barW) / 2;
        return new Rect(barX, 8, barW, 22);
    }

    @Override
    protected void init() {
        super.init();
        hudWidgets.clear();
        draggingId = null;
        snapGuideX = null;
        snapGuideY = null;

        for (DeostoneModule mod : enabledHudModules()) {
            HudElementWidget widget = new HudElementWidget(mod);
            hudWidgets.add(widget);
            addRenderableWidget(widget);
        }

        int btnW = 84;
        int btnH = 20;
        int btnX = (width - btnW) / 2;
        int btnY = Math.max(36, height - 32);
        addRenderableWidget(new DoneButton(btnX, btnY, btnW, btnH, registry.config(), this::onClose));
    }

    @Override
    public void extractRenderState(GuiGraphicsExtractor g, int mouseX, int mouseY, float partialTick) {
        g.fill(0, 0, width, height, 0x6609090B);

        // Top bar fades slightly while dragging
        float chromeAlpha = draggingId != null ? 0.35f : 0.95f;
        Rect bar = barRect();
        Theme.drawBorderedRect(
                g,
                bar.x(),
                bar.y(),
                bar.w(),
                bar.h(),
                Theme.withAlpha(Theme.CARD, chromeAlpha),
                Theme.withAlpha(Theme.BORDER, chromeAlpha)
        );
        String title = font.plainSubstrByWidth("HUD Editor  |  Drag boxes  |  ESC", Math.max(40, bar.w() - 16));
        g.centeredText(
                font,
                title,
                bar.x() + bar.w() / 2,
                bar.y() + 7,
                Theme.withAlpha(Theme.TEXT_PRIMARY, chromeAlpha)
        );

        // Theme-accent snapping guides
        int accent = Theme.accent(registry.config());
        if (snapGuideX != null) {
            g.fill(snapGuideX, 0, snapGuideX + 1, height, accent);
        }
        if (snapGuideY != null) {
            g.fill(0, snapGuideY, width, snapGuideY + 1, accent);
        }

        if (hudWidgets.isEmpty()) {
            g.centeredText(font, "No HUD modules enabled", width / 2, height / 2 - 4, Theme.TEXT_SECONDARY);
        }

        super.extractRenderState(g, mouseX, mouseY, partialTick);
    }

    @Override
    public boolean keyPressed(KeyEvent event) {
        if (event.key() == InputConstants.KEY_ESCAPE || event.key() == InputConstants.KEY_RSHIFT) {
            onClose();
            return true;
        }
        return super.keyPressed(event);
    }

    @Override
    public void onClose() {
        draggingId = null;
        snapGuideX = null;
        snapGuideY = null;
        registry.config().save();
        Minecraft.getInstance().gui.setScreen(parent);
    }

    @Override
    public boolean isPauseScreen() {
        return false;
    }

    private final class HudElementWidget extends AbstractWidget {
        private final DeostoneModule mod;
        private double dragOffsetX = 0;
        private double dragOffsetY = 0;

        HudElementWidget(DeostoneModule mod) {
            super(
                    mod.state().hudX,
                    mod.state().hudY,
                    hudRenderer.widthFor(mod.id()),
                    hudRenderer.heightFor(mod.id()),
                    Component.literal(mod.name())
            );
            this.mod = mod;
        }

        @Override
        protected void extractWidgetRenderState(GuiGraphicsExtractor g, int mouseX, int mouseY, float partialTick) {
            boolean isDragged = mod.id().equals(draggingId);
            float boxAlpha = (draggingId == null || isDragged) ? 1.0f : 0.45f;
            int x = getX();
            int y = getY();
            int bw = getWidth();
            int bh = getHeight();

            Minecraft mc = Minecraft.getInstance();
            if (ModuleRegistry.HUD_TELEMETRY.equals(mod.id())) {
                hudRenderer.renderTelemetry(g, mc, x, y, boxAlpha, true);
            } else if (ModuleRegistry.HUD_COMBAT_STATUS.equals(mod.id())) {
                hudRenderer.renderCombatStatus(g, mc, x, y, boxAlpha, true);
            } else if (ModuleRegistry.KEYSTROKES.equals(mod.id())) {
                hudRenderer.renderKeystrokes(g, mc, x, y, boxAlpha, true);
            } else if (ModuleRegistry.TOTEM_COUNTER.equals(mod.id())) {
                hudRenderer.renderTotemCounter(g, mc, x, y, boxAlpha, true);
            }

            int outline;
            if (isDragged) {
                outline = Theme.accent(registry.config());
            } else if (isHoveredOrFocused()) {
                outline = Theme.withAlpha(Theme.TEXT_PRIMARY, boxAlpha * 0.85f);
            } else {
                outline = Theme.withAlpha(Theme.TEXT_SECONDARY, boxAlpha * 0.6f);
            }
            g.fill(x, y, x + bw, y + 1, outline);
            g.fill(x, y + bh - 1, x + bw, y + bh, outline);
            g.fill(x, y, x + 1, y + bh, outline);
            g.fill(x + bw - 1, y, x + bw, y + bh, outline);
        }

        @Override
        public void onClick(MouseButtonEvent event, boolean doubleClick) {
            draggingId = mod.id();
            dragOffsetX = event.x() - getX();
            dragOffsetY = event.y() - getY();
        }

        @Override
        protected void onDrag(MouseButtonEvent event, double deltaX, double deltaY) {
            int w = getWidth();
            int h = getHeight();
            int rawX = (int) Math.round(event.x() - dragOffsetX);
            int rawY = (int) Math.round(event.y() - dragOffsetY);

            int clampedX = Math.max(2, Math.min(HudEditorScreen.this.width - w - 2, rawX));
            int clampedY = Math.max(2, Math.min(HudEditorScreen.this.height - h - 2, rawY));

            snapGuideX = null;
            snapGuideY = null;

            // Snap center X to screen center
            int centerX = clampedX + w / 2;
            int screenCenterX = HudEditorScreen.this.width / 2;
            if (Math.abs(centerX - screenCenterX) <= SNAP_THRESHOLD) {
                clampedX = screenCenterX - w / 2;
                snapGuideX = screenCenterX;
            }

            // Snap center Y to screen center
            int centerY = clampedY + h / 2;
            int screenCenterY = HudEditorScreen.this.height / 2;
            if (Math.abs(centerY - screenCenterY) <= SNAP_THRESHOLD) {
                clampedY = screenCenterY - h / 2;
                snapGuideY = screenCenterY;
            }

            mod.state().hudX = clampedX;
            mod.state().hudY = clampedY;
            setX(clampedX);
            setY(clampedY);
        }

        @Override
        public void onRelease(MouseButtonEvent event) {
            if (mod.id().equals(draggingId)) {
                draggingId = null;
                snapGuideX = null;
                snapGuideY = null;
                registry.config().save();
            }
        }

        @Override
        public void playDownSound(SoundManager soundManager) {
            // Silent drag interaction for HUD boxes
        }

        @Override
        protected void updateWidgetNarration(NarrationElementOutput output) {
            this.defaultButtonNarrationText(output);
        }
    }

    private static final class DoneButton extends AbstractButton {
        private final ProfileConfig config;
        private final Runnable onPressAction;

        DoneButton(int x, int y, int width, int height, ProfileConfig config, Runnable onPressAction) {
            super(x, y, width, height, Component.literal("Done"));
            this.config = config;
            this.onPressAction = onPressAction;
        }

        @Override
        public void onPress(InputWithModifiers input) {
            onPressAction.run();
        }

        @Override
        protected void extractContents(GuiGraphicsExtractor g, int mouseX, int mouseY, float partialTick) {
            int accent = Theme.accent(config);
            int fill = isHoveredOrFocused() ? accent : Theme.withAlpha(accent, 0.33f);
            Theme.drawBorderedRect(g, getX(), getY(), getWidth(), getHeight(), fill, accent);
            Font font = Minecraft.getInstance().font;
            int textCol = isHoveredOrFocused() ? Theme.contrastText(accent) : Theme.TEXT_PRIMARY;
            g.centeredText(font, "Done", getX() + getWidth() / 2, getY() + (getHeight() - 8) / 2, textCol);
        }

        @Override
        protected void updateWidgetNarration(NarrationElementOutput output) {
            this.defaultButtonNarrationText(output);
        }
    }
}
