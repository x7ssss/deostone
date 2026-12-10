package io.deostone.modern.ui;

import com.mojang.blaze3d.platform.InputConstants;
import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.hud.ArmorStatusOverlay;
import io.deostone.modern.hud.CrosshairRenderer;
import io.deostone.modern.hud.HudEditorScreen;
import io.deostone.modern.hud.HudRenderer;
import io.deostone.modern.hud.KeystrokesOverlay;
import io.deostone.modern.hud.PotionStatusOverlay;
import io.deostone.modern.module.Category;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.AbstractButton;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.narration.NarrationElementOutput;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.InputWithModifiers;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.network.chat.Component;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.function.IntSupplier;

/**
 * Matte-Dark Right-Shift ClickGUI backed by native Screen widgets (addRenderableWidget).
 */
public final class ClickGuiScreen extends Screen {
    private static final Logger LOGGER = LoggerFactory.getLogger("Deostone");
    private static final int MAX_PANEL_W = 460;
    private static final int MAX_PANEL_H = 300;
    private static final int BTN_IDLE = 0xFF18181B;
    private static final int BTN_HOVER = 0xFF23232A;
    private static final int BTN_BORDER = 0xFF27272A;
    private static final String[] CROSSHAIR_SHAPES = {"Cross", "Dot", "Cross+Dot"};
    private static final String[] CROSSHAIR_COLORS = {"White", "Red", "Cyan", "Green"};
    private static final String[] TIME_PRESETS = {"Server", "Day", "Noon", "Sunset", "Midnight"};
    private static final String[] WEATHER_PRESETS = {"Server", "Clear", "Rain"};
    private static final String[] CHAT_TIMESTAMP_FORMATS = {"24h", "12h"};

    private enum ButtonStyle {
        PILL,
        TAB,
        OUTLINE,
        STAR
    }

    private final ModuleRegistry registry;
    private final HudRenderer hudRenderer;

    private Category selectedCategory = Category.ALL;
    private String searchQuery = "";
    private double scrollOffset = 0.0;
    private double maxScroll = 0.0;

    private DeostoneModule editingModule = null;
    private boolean capturingKeybind = false;

    private EditBox searchBox;
    private EditBox aliasBox;

    // Non-interactive layout geometry for background/card/label rendering
    private int layoutPx;
    private int layoutPy;
    private int layoutPw;
    private int layoutPh;
    private int layoutHdrH;
    private int searchBoxX;
    private int searchBoxY;
    private int searchBoxW;
    private int searchBoxH;
    private int listX;
    private int listY;
    private int listW;
    private int listH;
    private int backBtnRight;
    private int backBtnY;

    private record CardVisual(DeostoneModule module, int x, int y, int w, int h, int nameLimitX, boolean restricted) {}

    private record SettingsVisual(int x, int y, int w, int h, String label, String stepperValue, int stepperValX, int stepperValW) {}

    private final List<CardVisual> cardVisuals = new ArrayList<>();
    private final List<SettingsVisual> settingsVisuals = new ArrayList<>();
    private final List<AbstractWidget> dynamicWidgets = new ArrayList<>();

    public ClickGuiScreen(ModuleRegistry registry, HudRenderer hudRenderer) {
        super(Component.literal("Deostone Client"));
        this.registry = registry;
        this.hudRenderer = hudRenderer;
    }

    @Override
    protected void init() {
        super.init();
        boolean wasSearchFocused = searchBox != null && searchBox.isFocused();
        int searchCursor = searchBox != null ? searchBox.getCursorPosition() : 0;
        boolean wasAliasFocused = aliasBox != null && aliasBox.isFocused();
        dynamicWidgets.clear();

        layoutPw = Math.max(240, Math.min(MAX_PANEL_W, width - 16));
        layoutPh = Math.max(160, Math.min(MAX_PANEL_H, height - 16));
        layoutPx = Math.max(4, (width - layoutPw) / 2);
        layoutPy = Math.max(4, (height - layoutPh) / 2);
        layoutHdrH = headerH(layoutPx, layoutPw);

        // Top bar: Search EditBox + Theme + Clean: ON/OFF + Edit HUD
        searchBoxX = searchX(layoutPx, layoutPw);
        searchBoxY = searchY(layoutPx, layoutPy, layoutPw);
        searchBoxW = searchW(layoutPx, layoutPw);
        searchBoxH = searchH(layoutPx, layoutPw);

        if (editingModule == null) {
            if (searchBox == null) {
                searchBox = new EditBox(
                        font,
                        searchBoxX + 5,
                        searchBoxY + (searchBoxH - 8) / 2,
                        Math.max(16, searchBoxW - 10),
                        12,
                        Component.literal("Search")
                );
                searchBox.setBordered(false);
                searchBox.setMaxLength(48);
                searchBox.setTextColor(Theme.TEXT_PRIMARY);
                searchBox.setHint(Component.literal("Search..."));
                searchBox.setValue(searchQuery);
                searchBox.setResponder(text -> {
                    if (!searchQuery.equals(text)) {
                        searchQuery = text;
                        scrollOffset = 0.0;
                        rebuildListOnly();
                    }
                });
            } else {
                searchBox.setX(searchBoxX + 5);
                searchBox.setY(searchBoxY + (searchBoxH - 8) / 2);
                searchBox.setWidth(Math.max(16, searchBoxW - 10));
            }
            addRenderableWidget(searchBox);
            if (wasSearchFocused) {
                setFocused(searchBox);
                searchBox.setFocused(true);
                int clamped = Math.min(searchCursor, searchBox.getValue().length());
                searchBox.setCursorPosition(clamped);
                searchBox.setHighlightPos(clamped);
            }
        }

        String activeTheme = Theme.normalizePreset(registry.config().theme);
        addRenderableWidget(new MatteButton(
                themeBtnX(layoutPx, layoutPw),
                layoutPy + 7,
                themeBtnW(layoutPw),
                18,
                activeTheme,
                "Theme: " + activeTheme,
                false,
                ButtonStyle.PILL,
                () -> Theme.accent(registry.config()),
                () -> {
                    registry.config().theme = Theme.nextPreset(registry.config().theme);
                    registry.config().save();
                    rebuildWidgets();
                }
        ));

        boolean clean = registry.config().cleanView;
        String cleanLabel = clean ? "Clean: ON" : "Clean: OFF";
        addRenderableWidget(new MatteButton(
                cleanBtnX(layoutPx, layoutPw),
                layoutPy + 7,
                cleanBtnW(layoutPw),
                18,
                cleanLabel,
                cleanLabel,
                clean,
                ButtonStyle.PILL,
                null,
                () -> {
                    registry.config().cleanView = !registry.config().cleanView;
                    registry.config().save();
                    rebuildWidgets();
                }
        ));

        addRenderableWidget(new MatteButton(
                hudBtnX(layoutPx, layoutPw),
                layoutPy + 7,
                hudBtnW(layoutPw),
                18,
                "Edit HUD",
                "Edit HUD",
                false,
                ButtonStyle.OUTLINE,
                null,
                () -> Minecraft.getInstance().gui.setScreen(new HudEditorScreen(registry, hudRenderer, this))
        ));

        int tabX = layoutPx + 10;
        int tabY = tabY(layoutPx, layoutPy, layoutPw);
        int tabH = 18;
        listX = layoutPx + 10;
        listY = listY(layoutPx, layoutPy, layoutPw);
        listW = layoutPw - 20;
        listH = listH(layoutPx, layoutPy, layoutPw, layoutPh);

        cardVisuals.clear();
        settingsVisuals.clear();

        if (editingModule != null) {
            int backW = 48;
            backBtnRight = tabX + backW;
            backBtnY = tabY;
            addDynamicWidget(new MatteButton(
                    tabX,
                    tabY,
                    backW,
                    tabH,
                    "< Back",
                    "< Back",
                    false,
                    ButtonStyle.PILL,
                    null,
                    this::closeSettingsView
            ));
            buildSettingsWidgets(wasAliasFocused);
            return;
        }

        buildBrowseWidgets();
    }

    private void rebuildListOnly() {
        if (editingModule != null) {
            return;
        }
        for (AbstractWidget w : dynamicWidgets) {
            removeWidget(w);
        }
        dynamicWidgets.clear();
        cardVisuals.clear();
        buildBrowseWidgets();
    }

    private <T extends AbstractWidget> T addDynamicWidget(T widget) {
        dynamicWidgets.add(widget);
        return addRenderableWidget(widget);
    }

    private void buildBrowseWidgets() {
        boolean clean = registry.config().cleanView;
        int tabX = layoutPx + 10;
        int tabY = tabY(layoutPx, layoutPy, layoutPw);
        int tabH = 18;

        // Category tabs: All, PvP, Performance, QoL, HUD
        int tabW = tabW(layoutPw);
        for (Category cat : Category.values()) {
            String tabLabel = font.plainSubstrByWidth(cat.label(), Math.max(16, tabW - 6));
            boolean active = cat == selectedCategory;
            addDynamicWidget(new MatteButton(
                    tabX,
                    tabY,
                    tabW,
                    tabH,
                    tabLabel,
                    "Tab: " + cat.label(),
                    active,
                    ButtonStyle.TAB,
                    null,
                    () -> {
                        selectedCategory = cat;
                        scrollOffset = 0.0;
                        rebuildListOnly();
                    }
            ));
            tabX += tabW + 4;
        }

        // Module rows
        int cardH = clean ? 26 : 42;
        int gap = 6;
        List<DeostoneModule> mods = filteredModules();
        int totalH = mods.isEmpty() ? 0 : mods.size() * (cardH + gap) - gap;
        maxScroll = Math.max(0.0, totalH - listH);
        scrollOffset = Math.max(0.0, Math.min(maxScroll, scrollOffset));

        int cy = listY - (int) Math.round(scrollOffset);
        for (DeostoneModule mod : mods) {
            boolean restricted = registry.policyGate().isModuleRestricted(mod.id());
            int nameLimitX = listX + listW - 8;

            int starSize = 14;
            int starX = listX + 6;
            int starY = clean ? cy + (cardH - starSize) / 2 : cy + 5;
            addClippedStarButton(
                    starX,
                    starY,
                    starSize,
                    starSize,
                    mod.isFavorite(),
                    mod.name() + " Favorite",
                    () -> {
                        mod.toggleFavorite();
                        registry.config().save();
                        rebuildListOnly();
                    }
            );

            if (restricted) {
                String badgeText = layoutPw < 320 ? "Policy Locked" : "Locked by server policy";
                nameLimitX = listX + listW - (font.width(badgeText) + 10) - 8;
            } else {
                int pillW = 36;
                int pillH = 14;
                int pillX = listX + listW - pillW - 8;
                int pillY = clean ? cy + (cardH - pillH) / 2 : cy + 5;
                nameLimitX = pillX;

                String toggleLabel = mod.isEnabled() ? "ON" : "OFF";
                addClippedButton(
                        pillX,
                        pillY,
                        pillW,
                        pillH,
                        toggleLabel,
                        mod.name() + " " + toggleLabel,
                        mod.isEnabled(),
                        null,
                        () -> {
                            mod.toggle();
                            registry.config().save();
                            rebuildListOnly();
                        }
                );

                if (hasSettings(mod.id())) {
                    int cfgW = 44;
                    int cfgX = pillX - cfgW - 5;
                    nameLimitX = cfgX;
                    addClippedButton(
                            cfgX,
                            pillY,
                            cfgW,
                            pillH,
                            "Config",
                            mod.name() + " Config",
                            false,
                            null,
                            () -> openSettingsView(mod)
                    );
                }
            }

            cardVisuals.add(new CardVisual(mod, listX, cy, listW, cardH, nameLimitX, restricted));
            cy += cardH + gap;
        }
    }

    private void buildSettingsWidgets(boolean wasAliasFocused) {
        ProfileConfig.ModuleState s = editingModule.state();
        String id = editingModule.id();
        boolean compactRows = ModuleRegistry.HUD_TELEMETRY.equals(id)
                || ModuleRegistry.KEYSTROKES.equals(id)
                || ModuleRegistry.ARMOR_STATUS.equals(id)
                || ModuleRegistry.POTION_STATUS.equals(id)
                || ModuleRegistry.CHAT_QOL.equals(id)
                || ModuleRegistry.UNFOCUSED_LIMITER.equals(id);
        int rowH = compactRows ? 24 : 28;
        int gap = compactRows ? 4 : 6;
        int rowCount = switch (id) {
            case ModuleRegistry.HUD_TELEMETRY, ModuleRegistry.KEYSTROKES -> 8;
            case ModuleRegistry.ARMOR_STATUS, ModuleRegistry.POTION_STATUS -> 7;
            case ModuleRegistry.CHAT_QOL -> 5;
            case ModuleRegistry.CUSTOM_CROSSHAIR, ModuleRegistry.UNFOCUSED_LIMITER -> 4;
            case ModuleRegistry.ZOOM, ModuleRegistry.PVP_VISUALS, ModuleRegistry.SCREEN_CLARITY, ModuleRegistry.TIME_CHANGER -> 2;
            default -> 1;
        };
        boolean armorSidePreview = ModuleRegistry.ARMOR_STATUS.equals(id)
                && listW >= 300
                && !"Horizontal".equalsIgnoreCase(s.armorOrientation);
        boolean potionSidePreview = ModuleRegistry.POTION_STATUS.equals(id) && listW >= 300;
        int rowW = listW;
        if (ModuleRegistry.CUSTOM_CROSSHAIR.equals(id) && listW >= 260) {
            rowW = listW - 80;
        } else if (ModuleRegistry.KEYSTROKES.equals(id) && listW >= 270) {
            rowW = listW - 116;
        } else if (armorSidePreview || potionSidePreview) {
            rowW = listW - 134;
        }
        int totalH = rowCount * (rowH + gap) - gap;
        if (ModuleRegistry.CUSTOM_CROSSHAIR.equals(id) && listW < 260) {
            totalH += 80;
        } else if (ModuleRegistry.HUD_TELEMETRY.equals(id)) {
            totalH += 82;
        } else if (ModuleRegistry.KEYSTROKES.equals(id) && listW < 270) {
            totalH += 144;
        } else if ((ModuleRegistry.ARMOR_STATUS.equals(id) && !armorSidePreview)
                || (ModuleRegistry.POTION_STATUS.equals(id) && !potionSidePreview)) {
            totalH += 108;
        }
        maxScroll = Math.max(0.0, totalH - listH);
        scrollOffset = Math.max(0.0, Math.min(maxScroll, scrollOffset));

        int ry = listY - (int) Math.round(scrollOffset);
        switch (id) {
            case ModuleRegistry.ARMOR_STATUS -> {
                String layout = s.armorLayout == null ? "Stat-Dense" : s.armorLayout;
                addCycleSetting(
                        listX, ry, rowW, rowH, "Layout", layout, null,
                        () -> {
                            s.armorLayout = nextIn(ArmorStatusOverlay.LAYOUTS, layout);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                String format = s.armorDurabilityFormat == null ? "Percent" : s.armorDurabilityFormat;
                addCycleSetting(
                        listX, ry, rowW, rowH, "Durability Format", format, null,
                        () -> {
                            s.armorDurabilityFormat = nextIn(ArmorStatusOverlay.DURABILITY_FORMATS, format);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                String orientation = s.armorOrientation == null ? "Vertical" : s.armorOrientation;
                addCycleSetting(
                        listX, ry, rowW, rowH, "Orientation", orientation, null,
                        () -> {
                            s.armorOrientation = nextIn(ArmorStatusOverlay.ORIENTATIONS, orientation);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Unbreakable", s.armorHideUnbreakable,
                        () -> {
                            s.armorHideUnbreakable = !s.armorHideUnbreakable;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Low Durability Alert", s.armorLowDurabilityAlert,
                        () -> {
                            s.armorLowDurabilityAlert = !s.armorLowDurabilityAlert;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Background", s.hideBackground,
                        () -> {
                            s.hideBackground = !s.hideBackground;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide in F3", s.hideInF3,
                        () -> {
                            s.hideInF3 = !s.hideInF3;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.POTION_STATUS -> {
                String mode = s.potionDisplayMode == null ? "Full" : s.potionDisplayMode;
                addCycleSetting(
                        listX, ry, rowW, rowH, "Display Mode", mode, null,
                        () -> {
                            s.potionDisplayMode = nextIn(PotionStatusOverlay.DISPLAY_MODES, mode);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Vanilla Icons", s.potionHideVanillaIcons,
                        () -> {
                            s.potionHideVanillaIcons = !s.potionHideVanillaIcons;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Ambient / Beacon", s.potionHideAmbient,
                        () -> {
                            s.potionHideAmbient = !s.potionHideAmbient;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, rowW, rowH, "Blink Threshold", s.potionBlinkThreshold + "s",
                        () -> {
                            s.potionBlinkThreshold = Math.max(0, Math.min(60, s.potionBlinkThreshold - 5));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.potionBlinkThreshold = Math.max(0, Math.min(60, s.potionBlinkThreshold + 5));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Reversed Text", s.potionReversedText,
                        () -> {
                            s.potionReversedText = !s.potionReversedText;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Background", s.hideBackground,
                        () -> {
                            s.hideBackground = !s.hideBackground;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide in F3", s.hideInF3,
                        () -> {
                            s.hideInF3 = !s.hideInF3;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.HUD_TELEMETRY -> {
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show FPS", s.showFps,
                        () -> {
                            s.showFps = !s.showFps;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Ping", s.showPing,
                        () -> {
                            s.showPing = !s.showPing;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Coordinates (XYZ)", s.showCoords,
                        () -> {
                            s.showCoords = !s.showCoords;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Nether 1:8", s.showNetherCoords,
                        () -> {
                            s.showNetherCoords = !s.showNetherCoords;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Biome", s.showBiome,
                        () -> {
                            s.showBiome = !s.showBiome;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide XYZ", s.hideXyz,
                        () -> {
                            s.hideXyz = !s.hideXyz;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Facing", s.showFacing,
                        () -> {
                            s.showFacing = !s.showFacing;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Background", s.hideBackground,
                        () -> {
                            s.hideBackground = !s.hideBackground;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.KEYSTROKES -> {
                addToggleSetting(
                        listX, ry, rowW, rowH, "Use Arrow Symbols", s.keystrokesArrows,
                        () -> {
                            s.keystrokesArrows = !s.keystrokesArrows;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Spacebar", s.keystrokesShowSpace,
                        () -> {
                            s.keystrokesShowSpace = !s.keystrokesShowSpace;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Sneak Key", s.keystrokesShowSneak,
                        () -> {
                            s.keystrokesShowSneak = !s.keystrokesShowSneak;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show Mouse Buttons", s.keystrokesShowMouse,
                        () -> {
                            s.keystrokesShowMouse = !s.keystrokesShowMouse;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Show CPS", s.keystrokesShowCps,
                        () -> {
                            s.keystrokesShowCps = !s.keystrokesShowCps;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, rowW, rowH, "Fade Delay", s.keystrokesFadeMs + " ms",
                        () -> {
                            s.keystrokesFadeMs = Math.max(0, Math.min(300, s.keystrokesFadeMs - 25));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.keystrokesFadeMs = Math.max(0, Math.min(300, s.keystrokesFadeMs + 25));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                String colorMode = s.keystrokesColorMode == null ? "Theme Accent" : s.keystrokesColorMode;
                addCycleSetting(
                        listX, ry, rowW, rowH, "Color Mode", colorMode, keystrokesSwatchSupplier(colorMode),
                        () -> {
                            s.keystrokesColorMode = nextIn(KeystrokesOverlay.COLOR_MODES, colorMode);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, rowW, rowH, "Hide Background", s.hideBackground,
                        () -> {
                            s.hideBackground = !s.hideBackground;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.TOGGLE_SPRINT -> addToggleSetting(
                    listX, ry, listW, rowH, "Toggle Sneak", s.toggleSneak,
                    () -> {
                        s.toggleSneak = !s.toggleSneak;
                        registry.config().save();
                        rebuildWidgets();
                    }
            );
            case ModuleRegistry.ZOOM -> {
                addToggleSetting(
                        listX, ry, listW, rowH, "Smooth Zoom", s.smoothZoom,
                        () -> {
                            s.smoothZoom = !s.smoothZoom;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, listW, rowH, "Zoom Factor", String.format(Locale.ROOT, "%.2fx", s.zoomFactor),
                        () -> {
                            s.zoomFactor = Math.max(0.08, Math.min(0.75, s.zoomFactor - 0.04));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.zoomFactor = Math.max(0.08, Math.min(0.75, s.zoomFactor + 0.04));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.CUSTOM_CROSSHAIR -> {
                addCycleSetting(
                        listX, ry, rowW, rowH, "Shape", s.crosshairShape, null,
                        () -> {
                            s.crosshairShape = nextIn(CROSSHAIR_SHAPES, s.crosshairShape);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, rowW, rowH, "Gap", s.crosshairGap + " px",
                        () -> {
                            s.crosshairGap = Math.max(1, Math.min(6, s.crosshairGap - 1));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.crosshairGap = Math.max(1, Math.min(6, s.crosshairGap + 1));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, rowW, rowH, "Thickness", s.crosshairThickness + " px",
                        () -> {
                            s.crosshairThickness = Math.max(1, Math.min(2, s.crosshairThickness - 1));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.crosshairThickness = Math.max(1, Math.min(2, s.crosshairThickness + 1));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                String colName = s.crosshairColor == null ? "White" : s.crosshairColor;
                addCycleSetting(
                        listX, ry, rowW, rowH, "Color", colName, () -> CrosshairRenderer.resolveColor(colName),
                        () -> {
                            s.crosshairColor = nextIn(CROSSHAIR_COLORS, s.crosshairColor);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.SNAPLOOK -> {
                String keyLabel = capturingKeybind
                        ? "Press key..."
                        : InputConstants.Type.KEYBOARD.getOrCreate(s.snaplookKey > 0 ? s.snaplookKey : InputConstants.KEY_V).getDisplayName().getString();
                addCycleSetting(
                        listX, ry, listW, rowH, "Hold Keybind", keyLabel, null,
                        () -> {
                            capturingKeybind = true;
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.NICK_HIDER -> {
                int boxW = Math.min(130, Math.max(84, listW / 2 - 16));
                int boxH = 16;
                int boxX = listX + listW - boxW - 8;
                int boxY = ry + (rowH - boxH) / 2;
                settingsVisuals.add(new SettingsVisual(listX, ry, listW, rowH, "Display Alias", null, 0, 0));

                if (boxY >= listY && boxY + boxH <= listY + listH) {
                    if (aliasBox == null) {
                        aliasBox = new EditBox(font, boxX + 4, boxY + 4, boxW - 8, 10, Component.literal("Display Alias"));
                        aliasBox.setBordered(false);
                        aliasBox.setMaxLength(16);
                        aliasBox.setTextColor(Theme.TEXT_PRIMARY);
                        aliasBox.setResponder(text -> {
                            s.nickAlias = text;
                            registry.config().save();
                        });
                    } else {
                        aliasBox.setX(boxX + 4);
                        aliasBox.setY(boxY + 4);
                        aliasBox.setWidth(boxW - 8);
                    }
                    String alias = s.nickAlias == null ? "" : s.nickAlias;
                    if (!aliasBox.getValue().equals(alias)) {
                        aliasBox.setValue(alias);
                    }
                    addRenderableWidget(aliasBox);
                    if (wasAliasFocused) {
                        setFocused(aliasBox);
                        aliasBox.setFocused(true);
                    }
                }
            }
            case ModuleRegistry.PVP_VISUALS -> {
                addToggleSetting(
                        listX, ry, listW, rowH, "Low Fire", s.lowFire,
                        () -> {
                            s.lowFire = !s.lowFire;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, listW, rowH, "Reduced Hurt Cam", s.reducedHurtCam,
                        () -> {
                            s.reducedHurtCam = !s.reducedHurtCam;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.TOTEM_COUNTER -> addToggleSetting(
                    listX, ry, listW, rowH, "Pop Alert", s.totemPopAlert,
                    () -> {
                        s.totemPopAlert = !s.totemPopAlert;
                        registry.config().save();
                        rebuildWidgets();
                    }
            );
            case ModuleRegistry.SCREEN_CLARITY -> {
                addToggleSetting(
                        listX, ry, listW, rowH, "No Pumpkin Blur", s.noPumpkinBlur,
                        () -> {
                            s.noPumpkinBlur = !s.noPumpkinBlur;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, listW, rowH, "No Vignette", s.noVignette,
                        () -> {
                            s.noVignette = !s.noVignette;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.TIME_CHANGER -> {
                String timeLabel = s.timePreset == null ? "Server" : s.timePreset;
                addCycleSetting(
                        listX, ry, listW, rowH, "Time Preset", timeLabel, null,
                        () -> {
                            s.timePreset = nextIn(TIME_PRESETS, timeLabel);
                            registry.config().save();
                            invalidateLevelEnvironment();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                String weatherLabel = s.weatherPreset == null ? "Server" : s.weatherPreset;
                addCycleSetting(
                        listX, ry, listW, rowH, "Weather Override", weatherLabel, null,
                        () -> {
                            s.weatherPreset = nextIn(WEATHER_PRESETS, weatherLabel);
                            registry.config().save();
                            invalidateLevelEnvironment();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.CHAT_QOL -> {
                addToggleSetting(
                        listX, ry, listW, rowH, "Timestamps", s.chatTimestamps,
                        () -> {
                            s.chatTimestamps = !s.chatTimestamps;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                String fmt = s.chatTimestampFormat == null ? "24h" : s.chatTimestampFormat;
                addCycleSetting(
                        listX, ry, listW, rowH, "Timestamp Format", fmt, null,
                        () -> {
                            s.chatTimestampFormat = nextIn(CHAT_TIMESTAMP_FORMATS, fmt);
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, listW, rowH, "Stack Duplicates", s.chatStackDuplicates,
                        () -> {
                            s.chatStackDuplicates = !s.chatStackDuplicates;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, listW, rowH, "Ctrl+Click Copy", s.chatCtrlClickCopy,
                        () -> {
                            s.chatCtrlClickCopy = !s.chatCtrlClickCopy;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, listW, rowH, "Extended History (4096)", s.chatExtendedHistory,
                        () -> {
                            s.chatExtendedHistory = !s.chatExtendedHistory;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            case ModuleRegistry.SCROLLABLE_TOOLTIPS -> addToggleSetting(
                    listX, ry, listW, rowH, "Prioritize Top", s.tooltipPrioritizeTop,
                    () -> {
                        s.tooltipPrioritizeTop = !s.tooltipPrioritizeTop;
                        registry.config().save();
                        rebuildWidgets();
                    }
            );
            case ModuleRegistry.UNFOCUSED_LIMITER -> {
                addStepperSetting(
                        listX, ry, listW, rowH, "Unfocused FPS", s.unfocusedFps + " FPS",
                        () -> {
                            s.unfocusedFps = Math.max(10, Math.min(60, s.unfocusedFps - 5));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.unfocusedFps = Math.max(10, Math.min(60, s.unfocusedFps + 5));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, listW, rowH, "Minimized FPS", s.minimizedFps + " FPS",
                        () -> {
                            s.minimizedFps = Math.max(5, Math.min(30, s.minimizedFps - 5));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.minimizedFps = Math.max(5, Math.min(30, s.minimizedFps + 5));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addToggleSetting(
                        listX, ry, listW, rowH, "Mute When Unfocused", s.muteWhenUnfocused,
                        () -> {
                            s.muteWhenUnfocused = !s.muteWhenUnfocused;
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
                ry += rowH + gap;
                addStepperSetting(
                        listX, ry, listW, rowH, "Unfocused Volume", s.unfocusedVolume + "%",
                        () -> {
                            s.unfocusedVolume = Math.max(0, Math.min(100, s.unfocusedVolume - 5));
                            registry.config().save();
                            rebuildWidgets();
                        },
                        () -> {
                            s.unfocusedVolume = Math.max(0, Math.min(100, s.unfocusedVolume + 5));
                            registry.config().save();
                            rebuildWidgets();
                        }
                );
            }
            default -> {}
        }
    }

    private void addToggleSetting(int x, int y, int w, int h, String label, boolean on, Runnable onClick) {
        int pillW = 42;
        int pillH = 16;
        int pillX = x + w - pillW - 8;
        int pillY = y + (h - pillH) / 2;
        String value = on ? "ON" : "OFF";
        addClippedButton(pillX, pillY, pillW, pillH, value, label + " " + value, on, null, onClick);
        settingsVisuals.add(new SettingsVisual(x, y, w, h, label, null, 0, 0));
    }

    private void addCycleSetting(int x, int y, int w, int h, String label, String value, IntSupplier swatchSupplier, Runnable onClick) {
        int pillW = Math.max(72, Math.min(116, font.width(value) + (swatchSupplier != null ? 28 : 16)));
        int pillH = 16;
        int pillX = x + w - pillW - 8;
        int pillY = y + (h - pillH) / 2;
        addClippedButton(pillX, pillY, pillW, pillH, value, label + ": " + value, false, swatchSupplier, onClick);
        settingsVisuals.add(new SettingsVisual(x, y, w, h, label, null, 0, 0));
    }

    private void addStepperSetting(int x, int y, int w, int h, String label, String value, Runnable onMinus, Runnable onPlus) {
        int btnW = 18;
        int btnH = 16;
        int valW = 46;
        int plusX = x + w - btnW - 8;
        int valX = plusX - valW - 4;
        int minusX = valX - btnW - 4;
        int btnY = y + (h - btnH) / 2;
        addClippedButton(minusX, btnY, btnW, btnH, "-", label + " -", false, null, onMinus);
        addClippedButton(plusX, btnY, btnW, btnH, "+", label + " +", false, null, onPlus);
        settingsVisuals.add(new SettingsVisual(x, y, w, h, label, value, valX, valW));
    }

    private void addClippedButton(
            int x,
            int y,
            int w,
            int h,
            String text,
            String logLabel,
            boolean active,
            IntSupplier swatchSupplier,
            Runnable onPress
    ) {
        int top = Math.max(y, listY);
        int bottom = Math.min(y + h, listY + listH);
        if (bottom - top < 8 || w <= 0) {
            return;
        }
        addDynamicWidget(new MatteButton(x, top, w, bottom - top, text, logLabel, active, ButtonStyle.PILL, swatchSupplier, onPress));
    }

    private void addClippedStarButton(
            int x,
            int y,
            int w,
            int h,
            boolean favorite,
            String logLabel,
            Runnable onPress
    ) {
        int top = Math.max(y, listY);
        int bottom = Math.min(y + h, listY + listH);
        if (bottom - top < 8 || w <= 0) {
            return;
        }
        String glyph = favorite ? "\u2605" : "\u2606";
        addDynamicWidget(new MatteButton(x, top, w, bottom - top, glyph, logLabel, favorite, ButtonStyle.STAR, null, onPress));
    }

    @Override
    public void extractBackground(GuiGraphicsExtractor g) {
        g.fill(0, 0, width, height, 0x88000000);
    }

    @Override
    public void extractRenderState(GuiGraphicsExtractor g) {
        extractBackground(g);

        Theme.drawBorderedRect(g, layoutPx, layoutPy, layoutPw, layoutPh, Theme.BG, Theme.BORDER);

        // Header bar
        g.fill(layoutPx + 1, layoutPy + 1, layoutPx + layoutPw - 1, layoutPy + layoutHdrH, Theme.CARD);
        g.fill(layoutPx + 1, layoutPy + layoutHdrH, layoutPx + layoutPw - 1, layoutPy + layoutHdrH + 1, Theme.BORDER);
        g.text(font, headerTitle(layoutPw), layoutPx + 10, layoutPy + 12, Theme.TEXT_PRIMARY, false);

        int accent = Theme.accent(registry.config());
        if (editingModule == null) {
            boolean searchFocused = searchBox != null && searchBox.isFocused();
            Theme.drawBorderedRect(
                    g,
                    searchBoxX,
                    searchBoxY,
                    searchBoxW,
                    searchBoxH,
                    Theme.BG,
                    searchFocused ? accent : Theme.BORDER
            );
        } else {
            String title = font.plainSubstrByWidth(editingModule.name() + " Settings", Math.max(40, layoutPw - 76));
            g.text(font, title, backBtnRight + 8, backBtnY + 5, Theme.TEXT_PRIMARY, false);
        }

        // Scissor-clipped card backgrounds & text (buttons render on top via super.extractRenderState)
        boolean clean = registry.config().cleanView;
        g.enableScissor(listX, listY, listX + listW, listY + listH);
        if (editingModule != null) {
            for (SettingsVisual row : settingsVisuals) {
                Theme.drawBorderedRect(g, row.x(), row.y(), row.w(), row.h(), Theme.CARD, Theme.BORDER);
                g.text(font, row.label(), row.x() + 8, row.y() + (row.h() - 8) / 2, Theme.TEXT_PRIMARY, false);
                if (row.stepperValue() != null) {
                    g.centeredText(
                            font,
                            row.stepperValue(),
                            row.stepperValX() + row.stepperValW() / 2,
                            row.y() + (row.h() - 8) / 2,
                            Theme.TEXT_PRIMARY
                    );
                } else if (ModuleRegistry.NICK_HIDER.equals(editingModule.id())) {
                    int boxW = Math.min(130, Math.max(84, row.w() / 2 - 16));
                    int boxH = 16;
                    int boxX = row.x() + row.w() - boxW - 8;
                    int boxY = row.y() + (row.h() - boxH) / 2;
                    boolean focused = aliasBox != null && aliasBox.isFocused();
                    Theme.drawBorderedRect(g, boxX, boxY, boxW, boxH, Theme.BG, focused ? accent : Theme.BORDER);
                }
            }
            String editId = editingModule.id();
            if (ModuleRegistry.CUSTOM_CROSSHAIR.equals(editId)) {
                int previewSize = 72;
                int previewX = listW >= 260
                        ? listX + listW - previewSize
                        : listX + (listW - previewSize) / 2;
                int previewY = listW >= 260
                        ? listY
                        : listY - (int) Math.round(scrollOffset) + 4 * (28 + 6);
                drawCrosshairPreview(g, previewX, previewY, previewSize, editingModule.state());
            } else if (ModuleRegistry.HUD_TELEMETRY.equals(editId)) {
                int previewY = listY - (int) Math.round(scrollOffset) + 8 * (24 + 4);
                int previewH = 74;
                drawTelemetryPreviewPane(g, listX, previewY, listW, previewH, editingModule.state());
            } else if (ModuleRegistry.KEYSTROKES.equals(editId)) {
                int previewW = listW >= 270 ? 108 : listW;
                int previewH = listW >= 270 ? Math.min(listH, 168) : 136;
                int previewX = listW >= 270 ? listX + listW - previewW : listX;
                int previewY = listW >= 270
                        ? listY
                        : listY - (int) Math.round(scrollOffset) + 226;
                drawKeystrokesPreviewPane(g, previewX, previewY, previewW, previewH, editingModule.state());
            } else if (ModuleRegistry.ARMOR_STATUS.equals(editId)) {
                boolean sidePreview = listW >= 300
                        && !"Horizontal".equalsIgnoreCase(editingModule.state().armorOrientation);
                int previewW = sidePreview ? 126 : listW;
                int previewH = sidePreview ? Math.min(listH, 192) : 96;
                int previewX = sidePreview ? listX + listW - previewW : listX;
                int previewY = sidePreview
                        ? listY
                        : listY - (int) Math.round(scrollOffset) + 7 * (24 + 4);
                drawArmorStatusPreviewPane(g, previewX, previewY, previewW, previewH, editingModule.state());
            } else if (ModuleRegistry.POTION_STATUS.equals(editId)) {
                int previewW = listW >= 300 ? 126 : listW;
                int previewH = listW >= 300 ? Math.min(listH, 192) : 100;
                int previewX = listW >= 300 ? listX + listW - previewW : listX;
                int previewY = listW >= 300
                        ? listY
                        : listY - (int) Math.round(scrollOffset) + 7 * (24 + 4);
                drawPotionStatusPreviewPane(g, previewX, previewY, previewW, previewH, editingModule.state());
            }
        } else {
            for (CardVisual card : cardVisuals) {
                DeostoneModule mod = card.module();
                Theme.drawBorderedRect(g, card.x(), card.y(), card.w(), card.h(), Theme.CARD, Theme.BORDER);
                if (card.restricted()) {
                    String badgeText = layoutPw < 320 ? "Policy Locked" : "Locked by server policy";
                    int badgeW = font.width(badgeText) + 10;
                    int badgeX = card.x() + card.w() - badgeW - 8;
                    int badgeH = 14;
                    int badgeY = clean ? card.y() + (card.h() - badgeH) / 2 : card.y() + 5;
                    Theme.drawBorderedRect(g, badgeX, badgeY, badgeW, badgeH, Theme.BG, Theme.BORDER);
                    g.centeredText(font, badgeText, badgeX + badgeW / 2, badgeY + 3, 0xFFD4A74A);
                }
                int nameX = card.x() + 24;
                String modName = font.plainSubstrByWidth(mod.name(), Math.max(24, card.nameLimitX() - nameX - 6));
                g.text(font, modName, nameX, clean ? card.y() + 9 : card.y() + 7, Theme.TEXT_PRIMARY, false);
                if (!clean) {
                    String desc = font.plainSubstrByWidth(mod.description(), Math.max(24, card.w() - 16));
                    g.text(font, desc, card.x() + 8, card.y() + 23, Theme.TEXT_SECONDARY, false);
                }
            }
        }
        g.disableScissor();

        // Render all native widgets (MatteButton + EditBox)
        super.extractRenderState(g);
    }

    @Override
    public boolean mouseScrolled(double mouseX, double mouseY, double horizontalAmount, double verticalAmount) {
        double next = Math.max(0.0, Math.min(maxScroll, scrollOffset - verticalAmount * 18.0));
        if (next != scrollOffset) {
            scrollOffset = next;
            if (editingModule == null) {
                rebuildListOnly();
            } else {
                rebuildWidgets();
            }
        }
        return true;
    }

    @Override
    public boolean keyPressed(KeyEvent event) {
        if (capturingKeybind && editingModule != null) {
            if (event.key() != InputConstants.KEY_ESCAPE) {
                editingModule.state().snaplookKey = event.key();
                registry.config().save();
            }
            capturingKeybind = false;
            rebuildWidgets();
            return true;
        }
        if (event.key() == InputConstants.KEY_ESCAPE) {
            if (editingModule != null) {
                closeSettingsView();
                return true;
            }
            onClose();
            return true;
        }
        if (event.key() == InputConstants.KEY_RSHIFT) {
            onClose();
            return true;
        }
        return super.keyPressed(event);
    }

    @Override
    public void onClose() {
        if (editingModule != null && ModuleRegistry.NICK_HIDER.equals(editingModule.id())
                && (editingModule.state().nickAlias == null || editingModule.state().nickAlias.isBlank())) {
            editingModule.state().nickAlias = "Deostone";
        }
        registry.config().save();
        super.onClose();
    }

    @Override
    public boolean isPauseScreen() {
        return false;
    }

    private void openSettingsView(DeostoneModule mod) {
        this.editingModule = mod;
        this.capturingKeybind = false;
        this.scrollOffset = 0.0;
        this.aliasBox = null;
        rebuildWidgets();
    }

    private void closeSettingsView() {
        if (editingModule != null && ModuleRegistry.NICK_HIDER.equals(editingModule.id())
                && (editingModule.state().nickAlias == null || editingModule.state().nickAlias.isBlank())) {
            editingModule.state().nickAlias = "Deostone";
        }
        this.editingModule = null;
        this.capturingKeybind = false;
        this.scrollOffset = 0.0;
        this.aliasBox = null;
        registry.config().save();
        rebuildWidgets();
    }

    private List<DeostoneModule> filteredModules() {
        String q = searchQuery.trim().toLowerCase(Locale.ROOT);
        List<DeostoneModule> favorites = new ArrayList<>();
        List<DeostoneModule> others = new ArrayList<>();
        for (DeostoneModule mod : registry.all()) {
            if (selectedCategory == Category.HUD) {
                if (mod.category() != Category.HUD && !mod.isHudElement() && !ModuleRegistry.CUSTOM_CROSSHAIR.equals(mod.id())) {
                    continue;
                }
            } else if (selectedCategory != Category.ALL && mod.category() != selectedCategory) {
                continue;
            }
            if (!q.isEmpty() && !matchesSearch(mod, q)) {
                continue;
            }
            if (mod.isFavorite()) {
                favorites.add(mod);
            } else {
                others.add(mod);
            }
        }
        favorites.addAll(others);
        return favorites;
    }

    private static boolean matchesSearch(DeostoneModule mod, String q) {
        String normalizedQ = q.replace("armour", "armor");
        String name = mod.name().toLowerCase(Locale.ROOT);
        String desc = mod.description().toLowerCase(Locale.ROOT);
        if (name.contains(q) || desc.contains(q) || name.contains(normalizedQ) || desc.contains(normalizedQ)) {
            return true;
        }
        for (String alias : mod.searchAliases()) {
            String low = alias.toLowerCase(Locale.ROOT);
            if (low.contains(q) || low.contains(normalizedQ)) {
                return true;
            }
        }
        for (String opt : mod.optionLabels()) {
            String low = opt.toLowerCase(Locale.ROOT);
            if (low.contains(q) || low.contains(normalizedQ)) {
                return true;
            }
        }
        return false;
    }

    private String headerTitle(int pw) {
        return pw < 390 ? "DEOSTONE" : "DEOSTONE 26+";
    }

    private int hudBtnW(int pw) {
        return pw < 350 ? 48 : 62;
    }

    private int hudBtnX(int px, int pw) {
        return px + pw - 8 - hudBtnW(pw);
    }

    private int cleanBtnW(int pw) {
        return pw < 350 ? 54 : 68;
    }

    private int cleanBtnX(int px, int pw) {
        return hudBtnX(px, pw) - 4 - cleanBtnW(pw);
    }

    private int themeBtnW(int pw) {
        return pw < 350 ? 60 : 76;
    }

    private int themeBtnX(int px, int pw) {
        return cleanBtnX(px, pw) - 4 - themeBtnW(pw);
    }

    private boolean singleRowHeader(int px, int pw) {
        int titleRight = px + 10 + font.width(headerTitle(pw)) + 8;
        return themeBtnX(px, pw) - titleRight >= 70;
    }

    private int headerH(int px, int pw) {
        return singleRowHeader(px, pw) ? 32 : 50;
    }

    private int searchX(int px, int pw) {
        return singleRowHeader(px, pw) ? px + 10 + font.width(headerTitle(pw)) + 8 : px + 10;
    }

    private int searchY(int px, int py, int pw) {
        return singleRowHeader(px, pw) ? py + 7 : py + 29;
    }

    private int searchW(int px, int pw) {
        return singleRowHeader(px, pw)
                ? themeBtnX(px, pw) - searchX(px, pw) - 6
                : pw - 20;
    }

    private int searchH(int px, int pw) {
        return singleRowHeader(px, pw) ? 18 : 16;
    }

    private int tabY(int px, int py, int pw) {
        return py + headerH(px, pw) + 6;
    }

    private int tabW(int pw) {
        int count = Category.values().length;
        return Math.max(36, (pw - 20 - (count - 1) * 4) / count);
    }

    private int listY(int px, int py, int pw) {
        return tabY(px, py, pw) + 18 + 6;
    }

    private int listH(int px, int py, int pw, int ph) {
        return Math.max(40, py + ph - 8 - listY(px, py, pw));
    }

    private static boolean hasSettings(String moduleId) {
        return ModuleRegistry.HUD_TELEMETRY.equals(moduleId)
                || ModuleRegistry.ARMOR_STATUS.equals(moduleId)
                || ModuleRegistry.POTION_STATUS.equals(moduleId)
                || ModuleRegistry.KEYSTROKES.equals(moduleId)
                || ModuleRegistry.TOGGLE_SPRINT.equals(moduleId)
                || ModuleRegistry.ZOOM.equals(moduleId)
                || ModuleRegistry.CUSTOM_CROSSHAIR.equals(moduleId)
                || ModuleRegistry.SNAPLOOK.equals(moduleId)
                || ModuleRegistry.NICK_HIDER.equals(moduleId)
                || ModuleRegistry.PVP_VISUALS.equals(moduleId)
                || ModuleRegistry.TOTEM_COUNTER.equals(moduleId)
                || ModuleRegistry.SCREEN_CLARITY.equals(moduleId)
                || ModuleRegistry.TIME_CHANGER.equals(moduleId)
                || ModuleRegistry.CHAT_QOL.equals(moduleId)
                || ModuleRegistry.SCROLLABLE_TOOLTIPS.equals(moduleId)
                || ModuleRegistry.UNFOCUSED_LIMITER.equals(moduleId);
    }

    private void drawArmorStatusPreviewPane(
            GuiGraphicsExtractor g,
            int px,
            int py,
            int pw,
            int ph,
            ProfileConfig.ModuleState state
    ) {
        Theme.drawBorderedRect(g, px, py, pw, ph, 0xFF0E0E11, Theme.BORDER);
        hudRenderer.renderArmorStatusPreview(g, font, px + 4, py + 6, pw - 8, ph - 20, state);
        g.centeredText(font, "Live Preview", px + pw / 2, py + ph - 12, Theme.TEXT_SECONDARY);
    }

    private void drawPotionStatusPreviewPane(
            GuiGraphicsExtractor g,
            int px,
            int py,
            int pw,
            int ph,
            ProfileConfig.ModuleState state
    ) {
        Theme.drawBorderedRect(g, px, py, pw, ph, 0xFF0E0E11, Theme.BORDER);
        hudRenderer.renderPotionStatusPreview(g, font, px + 4, py + 6, pw - 8, ph - 20, state);
        g.centeredText(font, "Live Preview", px + pw / 2, py + ph - 12, Theme.TEXT_SECONDARY);
    }

    private void drawTelemetryPreviewPane(
            GuiGraphicsExtractor g,
            int px,
            int py,
            int pw,
            int ph,
            ProfileConfig.ModuleState state
    ) {
        Theme.drawBorderedRect(g, px, py, pw, ph, 0xFF0E0E11, Theme.BORDER);
        g.text(font, "Live Preview", px + 8, py + 6, Theme.TEXT_SECONDARY, false);
        hudRenderer.renderTelemetryPreview(g, font, px + 8, py + 16, pw - 16, ph - 20, state);
    }

    private void drawKeystrokesPreviewPane(
            GuiGraphicsExtractor g,
            int px,
            int py,
            int pw,
            int ph,
            ProfileConfig.ModuleState state
    ) {
        Theme.drawBorderedRect(g, px, py, pw, ph, 0xFF0E0E11, Theme.BORDER);
        int kh = KeystrokesOverlay.heightFor(state);
        int drawX = px + (pw - KeystrokesOverlay.WIDTH) / 2;
        int drawY = py + Math.max(6, (ph - 16 - kh) / 2);
        hudRenderer.renderKeystrokesPreview(g, Minecraft.getInstance(), drawX, drawY, state);
        g.centeredText(font, "Live Preview", px + pw / 2, py + ph - 12, Theme.TEXT_SECONDARY);
    }

    private IntSupplier keystrokesSwatchSupplier(String mode) {
        return switch (mode) {
            case "Static Chroma" -> () -> Theme.chromaColor(System.currentTimeMillis(), 0.0f);
            case "Wave Chroma" -> () -> Theme.chromaColor(System.currentTimeMillis(), 0.25f);
            case "White" -> () -> 0xFFFFFFFF;
            default -> () -> Theme.accent(registry.config());
        };
    }

    private static void invalidateLevelEnvironment() {
        Minecraft mc = Minecraft.getInstance();
        if (mc != null && mc.level != null) {
            mc.level.environmentAttributes().invalidateTickCache();
        }
    }

    private void drawCrosshairPreview(
            GuiGraphicsExtractor g,
            int px,
            int py,
            int size,
            ProfileConfig.ModuleState state
    ) {
        Theme.drawBorderedRect(g, px, py, size, size, 0xFF111113, 0xFF27272A);
        int cx = px + size / 2;
        int cy = py + size / 2;
        // Faint center grid
        int gridColor = 0xFF1D1D22;
        g.fill(cx, py + 1, cx + 1, py + size - 1, gridColor);
        g.fill(px + 1, cy, px + size - 1, cy + 1, gridColor);
        g.fill(cx - 12, py + 1, cx - 11, py + size - 1, 0xFF17171B);
        g.fill(cx + 12, py + 1, cx + 13, py + size - 1, 0xFF17171B);
        g.fill(px + 1, cy - 12, px + size - 1, cy - 11, 0xFF17171B);
        g.fill(px + 1, cy + 12, px + size - 1, cy + 13, 0xFF17171B);
        CrosshairRenderer.renderAt(g, state, cx, cy);
        g.centeredText(font, "Preview", cx, py + size + 4, Theme.TEXT_SECONDARY);
    }

    private static String nextIn(String[] options, String current) {
        for (int i = 0; i < options.length; i++) {
            if (options[i].equalsIgnoreCase(current)) {
                return options[(i + 1) % options.length];
            }
        }
        return options[0];
    }

    private final class MatteButton extends AbstractButton {
        private final String label;
        private final String logLabel;
        private final boolean activeState;
        private final ButtonStyle style;
        private final IntSupplier swatchSupplier;
        private final Runnable onPressAction;

        MatteButton(
                int x,
                int y,
                int width,
                int height,
                String label,
                String logLabel,
                boolean activeState,
                ButtonStyle style,
                IntSupplier swatchSupplier,
                Runnable onPressAction
        ) {
            super(x, y, width, height, Component.literal(label));
            this.label = label;
            this.logLabel = logLabel;
            this.activeState = activeState;
            this.style = style;
            this.swatchSupplier = swatchSupplier;
            this.onPressAction = onPressAction;
        }

        @Override
        public void onPress(InputWithModifiers input) {
            LOGGER.info("[Deostone] Clicked: {}", logLabel);
            onPressAction.run();
        }

        @Override
        protected void extractContents(GuiGraphicsExtractor g) {
            int accent = Theme.accent(registry.config());
            boolean hovered = isHovered() || isFocused();
            int fill;
            int border;
            int textCol = Theme.TEXT_PRIMARY;
            if (style == ButtonStyle.TAB) {
                fill = activeState ? Theme.withAlpha(accent, 0.22f) : (hovered ? BTN_HOVER : BTN_IDLE);
                border = activeState ? accent : BTN_BORDER;
            } else if (style == ButtonStyle.OUTLINE) {
                fill = hovered ? BTN_HOVER : BTN_IDLE;
                border = accent;
            } else if (style == ButtonStyle.STAR) {
                fill = hovered ? BTN_HOVER : BTN_IDLE;
                border = activeState ? 0xFFFFC845 : BTN_BORDER;
                textCol = activeState ? 0xFFFFC845 : Theme.TEXT_SECONDARY;
            } else {
                fill = activeState ? accent : (hovered ? BTN_HOVER : BTN_IDLE);
                border = activeState ? accent : BTN_BORDER;
                if (activeState) {
                    textCol = Theme.contrastText(accent);
                }
            }
            Theme.drawBorderedRect(g, getX(), getY(), getWidth(), getHeight(), fill, border);

            Font font = Minecraft.getInstance().font;
            int textY = getY() + Math.max(1, (getHeight() - 8) / 2);
            if (swatchSupplier != null) {
                int swatchArgb = swatchSupplier.getAsInt();
                g.fill(getX() + 5, getY() + 4, getX() + 12, getY() + Math.max(5, getHeight() - 4), swatchArgb);
                g.centeredText(font, label, getX() + 10 + (getWidth() - 10) / 2, textY, textCol);
            } else {
                g.centeredText(font, label, getX() + getWidth() / 2, textY, textCol);
            }
        }

        @Override
        protected void updateWidgetNarration(NarrationElementOutput output) {
            this.defaultButtonNarrationText(output);
        }
    }
}
