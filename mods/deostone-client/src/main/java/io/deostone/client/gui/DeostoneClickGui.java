package io.deostone.client.gui;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ModuleCategory;
import io.deostone.client.modules.ModuleDescriptor;
import io.deostone.client.modules.ModuleOption;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.render.Window;
import org.lwjgl.input.Keyboard;
import org.lwjgl.input.Mouse;
import org.lwjgl.opengl.GL11;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Matte-dark muted-red ClickGUI bound to Right Shift.
 * Uses vanilla {@code fill} + {@code TextRenderer} directly to preserve Argentum's font path,
 * with HiDPI-safe OpenGL scissor clipping, mouse-wheel scrolling, and per-module sub-options.
 */
public final class DeostoneClickGui extends Screen {
    private static final int COL_BACKDROP = 0x90000000;
    private static final int COL_BG = 0xFF111113;
    private static final int COL_CARD = 0xFF18181B;
    private static final int COL_BORDER = 0xFF27272A;
    private static final int COL_ACCENT = 0xFFC93B3B;
    private static final int COL_ACTIVE_TINT = 0xFF2A1515;
    private static final int COL_TEXT = 0xFFEAEAEA;
    private static final int COL_MUTED = 0xFF8E8E93;

    private static final int COLS = 2;
    private static final int CARD_GAP = 8;
    private static final int CARD_H = 50;
    private static final int OPTION_ROW_H = 38;
    private static final int OPTION_ROW_GAP = 6;
    private static final int FOOTER_H = 22;
    private static final int LIST_TOP_OFFSET = 78;
    private static final int SETTINGS_LIST_TOP_OFFSET = 56;

    private final List<ModuleDescriptor> allModules = ModuleDescriptor.createRegistry();
    private final List<ModuleDescriptor> filtered = new ArrayList<>();
    private final List<ModuleOption> visibleOptions = new ArrayList<>();
    private final StringBuilder searchQuery = new StringBuilder();

    private ModuleCategory selectedCategory = ModuleCategory.ALL;
    private boolean searchFocused = true;
    private int scrollOffset = 0;

    private ModuleDescriptor activeSettingsModule = null;
    private int settingsScrollOffset = 0;

    private int panelX;
    private int panelY;
    private int panelW;
    private int panelH;

    @Override
    public void init() {
        Keyboard.enableRepeatEvents(true);
        this.panelW = Math.min(480, this.width - 32);
        this.panelH = Math.min(320, this.height - 32);
        this.panelX = (this.width - this.panelW) / 2;
        this.panelY = (this.height - this.panelH) / 2;
        rebuildFiltered();
        clampScroll();
        clampSettingsScroll();
    }

    @Override
    public void removed() {
        Keyboard.enableRepeatEvents(false);
        DeostoneClientMod.profiles().saveActiveProfile();
        DeostoneClientMod.profiles().saveGlobal();
    }

    @Override
    public boolean shouldPauseGame() {
        return false;
    }

    @Override
    public void handleMouse() {
        super.handleMouse();
        int dWheel = Mouse.getEventDWheel();
        if (dWheel != 0) {
            int step = dWheel > 0 ? -22 : 22;
            if (activeSettingsModule != null) {
                settingsScrollOffset += step;
                clampSettingsScroll();
            } else {
                scrollOffset += step;
                clampScroll();
            }
        }
    }

    private void rebuildFiltered() {
        filtered.clear();
        String query = searchQuery.toString().toLowerCase(Locale.ROOT).trim();
        for (ModuleDescriptor m : allModules) {
            if (selectedCategory != ModuleCategory.ALL && m.category != selectedCategory) {
                continue;
            }
            if (!query.isEmpty()) {
                boolean match = m.name.toLowerCase(Locale.ROOT).contains(query)
                        || m.description.toLowerCase(Locale.ROOT).contains(query)
                        || m.id.toLowerCase(Locale.ROOT).contains(query);
                if (!match) {
                    continue;
                }
            }
            filtered.add(m);
        }
        clampScroll();
    }

    private void rebuildVisibleOptions(ProfileConfig profile) {
        visibleOptions.clear();
        if (activeSettingsModule == null) {
            return;
        }
        for (ModuleOption opt : activeSettingsModule.options) {
            if (opt.isVisible(profile)) {
                visibleOptions.add(opt);
            }
        }
    }

    private int listTop() {
        return panelY + LIST_TOP_OFFSET;
    }

    private int settingsListTop() {
        return panelY + SETTINGS_LIST_TOP_OFFSET;
    }

    private int listBottom() {
        return panelY + panelH - FOOTER_H;
    }

    private int listHeight() {
        return Math.max(40, listBottom() - listTop());
    }

    private int settingsListHeight() {
        return Math.max(40, listBottom() - settingsListTop());
    }

    private int contentHeight() {
        int rows = (filtered.size() + COLS - 1) / COLS;
        if (rows <= 0) {
            return 0;
        }
        return rows * CARD_H + (rows - 1) * CARD_GAP;
    }

    private int settingsContentHeight(ProfileConfig profile) {
        rebuildVisibleOptions(profile);
        int count = visibleOptions.size();
        if (count <= 0) {
            return 0;
        }
        return count * OPTION_ROW_H + (count - 1) * OPTION_ROW_GAP;
    }

    private int maxScroll() {
        return Math.max(0, contentHeight() - listHeight());
    }

    private int maxSettingsScroll(ProfileConfig profile) {
        return Math.max(0, settingsContentHeight(profile) - settingsListHeight());
    }

    private void clampScroll() {
        int max = maxScroll();
        if (scrollOffset < 0) {
            scrollOffset = 0;
        } else if (scrollOffset > max) {
            scrollOffset = max;
        }
    }

    private void clampSettingsScroll() {
        int max = maxSettingsScroll(DeostoneClientMod.profile());
        if (settingsScrollOffset < 0) {
            settingsScrollOffset = 0;
        } else if (settingsScrollOffset > max) {
            settingsScrollOffset = max;
        }
    }

    @Override
    public void render(int mouseX, int mouseY, float tickDelta) {
        fill(0, 0, this.width, this.height, COL_BACKDROP);

        // Outer panel + 1px border
        drawBorderedRect(panelX, panelY, panelW, panelH, COL_BG, COL_BORDER);

        // Header bar
        int headerY = panelY + 8;
        this.textRenderer.drawWithShadow("DEOSTONE", panelX + 12, headerY + 4, COL_TEXT);

        boolean cleanView = DeostoneClientMod.profiles().global().cleanView;
        int cvW = 86;
        int cvH = 16;
        int cvX = panelX + panelW - cvW - 10;
        int cvY = headerY;

        int hudW = 62;
        int hudH = 16;
        int hudX = cvX - hudW - 6;
        int hudY = headerY;

        String profileLabel = "Profile: " + DeostoneClientMod.profile().id;
        int profX = panelX + 74;
        int profY = headerY;
        int maxProfW = Math.max(56, hudX - profX - 6);
        String trimmedProf = this.textRenderer.trim(profileLabel, maxProfW - 12);
        int profW = Math.min(maxProfW, this.textRenderer.getWidth(trimmedProf) + 12);
        boolean hoverProf = inRect(mouseX, mouseY, profX, profY, profW, 16);
        drawBorderedRect(profX, profY, profW, 16, hoverProf ? COL_ACTIVE_TINT : COL_CARD, hoverProf ? COL_ACCENT : COL_BORDER);
        this.textRenderer.drawWithShadow(trimmedProf, profX + 6, profY + 4, COL_TEXT);

        String domain = DeostoneClientMod.compliance().currentDomain();
        if (domain != null) {
            int srvX = profX + profW + 6;
            int maxSrvW = hudX - srvX - 6;
            if (maxSrvW >= 36) {
                String srvText = this.textRenderer.trim(domain, maxSrvW);
                this.textRenderer.drawWithShadow(srvText, srvX, headerY + 4, COL_MUTED);
            }
        }

        boolean hoverHud = inRect(mouseX, mouseY, hudX, hudY, hudW, hudH);
        drawBorderedRect(hudX, hudY, hudW, hudH, COL_CARD, hoverHud ? COL_ACCENT : COL_BORDER);
        String hudLabel = "Edit HUD";
        int hlw = this.textRenderer.getWidth(hudLabel);
        this.textRenderer.drawWithShadow(hudLabel, hudX + (hudW - hlw) / 2, hudY + 4, COL_TEXT);

        drawBorderedRect(
                cvX, cvY, cvW, cvH,
                cleanView ? COL_ACTIVE_TINT : COL_CARD,
                cleanView ? COL_ACCENT : COL_BORDER
        );
        String cvLabel = cleanView ? "Clean-View: ON" : "Clean-View: OFF";
        this.textRenderer.drawWithShadow(cvLabel, cvX + 6, cvY + 4, cleanView ? COL_TEXT : COL_MUTED);

        int viewBottom = listBottom();
        if (activeSettingsModule != null) {
            renderSettingsView(mouseX, mouseY, viewBottom);
        } else {
            renderModuleGrid(mouseX, mouseY, viewBottom);
        }

        // Pinned bottom footer divider + hint
        fill(panelX + 1, viewBottom, panelX + panelW - 1, viewBottom + 1, COL_BORDER);
        String footer = activeSettingsModule != null
                ? "Click options to configure  |  Esc: Back  |  Right Shift: Close"
                : "Right-click or '...' for module settings  |  Right Shift / Esc to close";
        String trimmedFooter = this.textRenderer.trim(footer, panelW - 20);
        this.textRenderer.drawWithShadow(trimmedFooter, panelX + 10, viewBottom + 7, COL_MUTED);
    }

    private void renderModuleGrid(int mouseX, int mouseY, int viewBottom) {
        // Search bar
        int searchX = panelX + 10;
        int searchY = panelY + 30;
        int searchW = panelW - 20;
        int searchH = 18;
        drawBorderedRect(searchX, searchY, searchW, searchH, COL_CARD, searchFocused ? COL_ACCENT : COL_BORDER);
        String displayQuery = searchQuery.length() == 0 ? "Search modules..." : searchQuery.toString();
        int queryCol = searchQuery.length() == 0 ? COL_MUTED : COL_TEXT;
        this.textRenderer.drawWithShadow(displayQuery, searchX + 6, searchY + 5, queryCol);

        // Category tabs
        int tabY = panelY + 54;
        int tabH = 18;
        int tabX = panelX + 10;
        ModuleCategory[] cats = ModuleCategory.values();
        int tabW = (panelW - 20 - (cats.length - 1) * 6) / cats.length;
        for (int i = 0; i < cats.length; i++) {
            ModuleCategory cat = cats[i];
            int bx = tabX + i * (tabW + 6);
            boolean active = cat == selectedCategory;
            drawBorderedRect(bx, tabY, tabW, tabH, active ? COL_ACTIVE_TINT : COL_CARD, active ? COL_ACCENT : COL_BORDER);
            int tw = this.textRenderer.getWidth(cat.label());
            this.textRenderer.drawWithShadow(cat.label(), bx + (tabW - tw) / 2, tabY + 5, active ? COL_TEXT : COL_MUTED);
        }

        // Scrollable viewport with HiDPI-safe OpenGL scissor clipping
        int viewTop = listTop();
        int viewHeight = listHeight();
        int gridX = panelX + 10;
        int maxScroll = maxScroll();
        int cardAreaW = panelW - 20 - (maxScroll > 0 ? 6 : 0);
        int cardW = (cardAreaW - CARD_GAP) / COLS;

        beginScissor(viewTop, viewBottom, viewHeight);

        ProfileConfig profile = DeostoneClientMod.profile();
        boolean mouseInViewport = mouseY >= viewTop && mouseY < viewBottom;
        for (int i = 0; i < filtered.size(); i++) {
            ModuleDescriptor mod = filtered.get(i);
            int col = i % COLS;
            int row = i / COLS;
            int cx = gridX + col * (cardW + CARD_GAP);
            int cy = viewTop + row * (CARD_H + CARD_GAP) - scrollOffset;

            if (cy + CARD_H < viewTop || cy > viewBottom) {
                continue;
            }

            boolean locked = mod.isLocked();
            boolean enabled = !locked && mod.isEnabled(profile);
            boolean hovered = mouseInViewport && inRect(mouseX, mouseY, cx, cy, cardW, CARD_H);

            int fillCol = enabled ? COL_ACTIVE_TINT : COL_CARD;
            int borderCol = enabled ? COL_ACCENT : (hovered ? 0xFF3F3F46 : COL_BORDER);
            drawBorderedRect(cx, cy, cardW, CARD_H, fillCol, borderCol);

            String pill = locked ? "LOCKED" : (enabled ? "ON" : "OFF");
            int pillW = this.textRenderer.getWidth(pill) + 10;
            int pillX = cx + cardW - pillW - 7;
            int pillY = cy + 5;

            int titleLimitX = pillX;
            if (mod.hasOptions()) {
                int cfgW = 16;
                int cfgX = pillX - cfgW - 4;
                int cfgY = cy + 5;
                boolean hoverCfg = mouseInViewport && inRect(mouseX, mouseY, cfgX, cfgY, cfgW, 13);
                drawBorderedRect(cfgX, cfgY, cfgW, 13, COL_BG, hoverCfg ? COL_ACCENT : COL_BORDER);
                this.textRenderer.drawWithShadow("...", cfgX + 3, cfgY + 2, hoverCfg ? COL_TEXT : COL_MUTED);
                titleLimitX = cfgX;
            }

            String title = this.textRenderer.trim(mod.name, Math.max(24, titleLimitX - (cx + 8) - 4));
            this.textRenderer.drawWithShadow(title, cx + 8, cy + 7, locked ? COL_MUTED : COL_TEXT);

            drawBorderedRect(
                    pillX, pillY, pillW, 13,
                    enabled ? COL_ACCENT : COL_BG,
                    enabled ? COL_ACCENT : COL_BORDER
            );
            this.textRenderer.drawWithShadow(pill, pillX + 5, pillY + 3, enabled ? COL_TEXT : COL_MUTED);

            String[] lines = wrapTwoLines(mod.description, cardW - 16);
            this.textRenderer.drawWithShadow(lines[0], cx + 8, cy + 23, COL_MUTED);
            if (!lines[1].isEmpty()) {
                this.textRenderer.drawWithShadow(lines[1], cx + 8, cy + 34, COL_MUTED);
            }
        }

        if (maxScroll > 0) {
            drawScrollbar(viewTop, viewBottom, viewHeight, contentHeight(), scrollOffset, maxScroll);
        }

        GL11.glDisable(GL11.GL_SCISSOR_TEST);
    }

    private void renderSettingsView(int mouseX, int mouseY, int viewBottom) {
        ProfileConfig profile = DeostoneClientMod.profile();
        ModuleDescriptor mod = activeSettingsModule;

        // Top settings bar: [< Back]   Module Name   [ON/OFF/LOCKED]
        int barY = panelY + 30;
        int backW = 54;
        int backH = 18;
        int backX = panelX + 10;
        boolean hoverBack = inRect(mouseX, mouseY, backX, barY, backW, backH);
        drawBorderedRect(backX, barY, backW, backH, COL_CARD, hoverBack ? COL_ACCENT : COL_BORDER);
        this.textRenderer.drawWithShadow("< Back", backX + 8, barY + 5, COL_TEXT);

        boolean locked = mod.isLocked();
        boolean enabled = !locked && mod.isEnabled(profile);
        String pill = locked ? "LOCKED" : (enabled ? "ON" : "OFF");
        int pillW = this.textRenderer.getWidth(pill) + 14;
        int pillX = panelX + panelW - pillW - 10;
        int pillY = barY + 2;
        drawBorderedRect(
                pillX, pillY, pillW, 14,
                enabled ? COL_ACCENT : COL_CARD,
                enabled ? COL_ACCENT : COL_BORDER
        );
        this.textRenderer.drawWithShadow(pill, pillX + 7, pillY + 3, enabled ? COL_TEXT : COL_MUTED);

        String titleText = this.textRenderer.trim(mod.name + " Settings", Math.max(40, pillX - (backX + backW + 14)));
        this.textRenderer.drawWithShadow(titleText, backX + backW + 10, barY + 5, COL_TEXT);

        // Options list
        int viewTop = settingsListTop();
        int viewHeight = settingsListHeight();
        int maxScroll = maxSettingsScroll(profile);
        int contentH = settingsContentHeight(profile);
        int rowX = panelX + 10;
        int rowW = panelW - 20 - (maxScroll > 0 ? 6 : 0);

        beginScissor(viewTop, viewBottom, viewHeight);
        boolean mouseInViewport = mouseY >= viewTop && mouseY < viewBottom;

        for (int i = 0; i < visibleOptions.size(); i++) {
            ModuleOption opt = visibleOptions.get(i);
            int ry = viewTop + i * (OPTION_ROW_H + OPTION_ROW_GAP) - settingsScrollOffset;
            if (ry + OPTION_ROW_H < viewTop || ry > viewBottom) {
                continue;
            }

            boolean isToggleOn = opt.kind == ModuleOption.Kind.TOGGLE && opt.isToggleOn(profile);
            boolean isCycle = opt.kind == ModuleOption.Kind.CYCLE;
            boolean hovered = mouseInViewport && inRect(mouseX, mouseY, rowX, ry, rowW, OPTION_ROW_H);

            int rowFill = isToggleOn ? COL_ACTIVE_TINT : COL_CARD;
            int rowBorder = isToggleOn ? COL_ACCENT : (hovered ? 0xFF3F3F46 : COL_BORDER);
            drawBorderedRect(rowX, ry, rowW, OPTION_ROW_H, rowFill, rowBorder);

            String val = opt.displayValue(profile);
            int valW = Math.max(36, this.textRenderer.getWidth(val) + 14);
            int valX = rowX + rowW - valW - 10;
            int valY = ry + (OPTION_ROW_H - 16) / 2;

            boolean accentPill = isToggleOn || isCycle;
            drawBorderedRect(
                    valX, valY, valW, 16,
                    isToggleOn ? COL_ACCENT : (isCycle ? COL_ACTIVE_TINT : COL_BG),
                    accentPill ? COL_ACCENT : COL_BORDER
            );
            int vw = this.textRenderer.getWidth(val);
            this.textRenderer.drawWithShadow(val, valX + (valW - vw) / 2, valY + 4, accentPill ? COL_TEXT : COL_MUTED);

            int textMaxW = Math.max(40, valX - (rowX + 10) - 8);
            String label = this.textRenderer.trim(opt.label, textMaxW);
            String desc = this.textRenderer.trim(opt.description, textMaxW);
            this.textRenderer.drawWithShadow(label, rowX + 10, ry + 7, COL_TEXT);
            this.textRenderer.drawWithShadow(desc, rowX + 10, ry + 20, COL_MUTED);
        }

        if (maxScroll > 0) {
            drawScrollbar(viewTop, viewBottom, viewHeight, contentH, settingsScrollOffset, maxScroll);
        }

        GL11.glDisable(GL11.GL_SCISSOR_TEST);
    }

    private void beginScissor(int viewTop, int viewBottom, int viewHeight) {
        Window window = new Window(this.minecraft);
        double scaleX = (double) this.minecraft.width / window.getScaledWidth();
        double scaleY = (double) this.minecraft.height / window.getScaledHeight();
        int scissorX = (int) Math.floor((panelX + 1) * scaleX);
        int scissorY = Math.max(0, (int) Math.floor((this.height - viewBottom) * scaleY));
        int scissorW = Math.max(0, (int) Math.ceil((panelW - 2) * scaleX));
        int scissorH = Math.max(0, (int) Math.ceil(viewHeight * scaleY));

        GL11.glEnable(GL11.GL_SCISSOR_TEST);
        GL11.glScissor(scissorX, scissorY, scissorW, scissorH);
    }

    private void drawScrollbar(int viewTop, int viewBottom, int viewHeight, int contentH, int offset, int max) {
        int barX = panelX + panelW - 7;
        int thumbH = Math.max(18, Math.round((float) viewHeight * (float) viewHeight / (float) contentH));
        thumbH = Math.min(viewHeight, thumbH);
        int thumbY = viewTop + Math.round((float) offset / (float) max * (float) (viewHeight - thumbH));
        fill(barX, viewTop, barX + 2, viewBottom, COL_BORDER);
        fill(barX, thumbY, barX + 2, thumbY + thumbH, COL_ACCENT);
    }

    @Override
    protected void mouseClicked(int mouseX, int mouseY, int button) {
        if (button != 0 && button != 1) {
            return;
        }

        int cvW = 86;
        int cvH = 16;
        int cvX = panelX + panelW - cvW - 10;
        int cvY = panelY + 8;

        int hudW = 62;
        int hudH = 16;
        int hudX = cvX - hudW - 6;
        int hudY = panelY + 8;

        String profileLabel = "Profile: " + DeostoneClientMod.profile().id;
        int profX = panelX + 74;
        int profY = panelY + 8;
        int maxProfW = Math.max(56, hudX - profX - 6);
        String trimmedProf = this.textRenderer.trim(profileLabel, maxProfW - 12);
        int profW = Math.min(maxProfW, this.textRenderer.getWidth(trimmedProf) + 12);
        if (button == 0 && inRect(mouseX, mouseY, profX, profY, profW, 16)) {
            DeostoneClientMod.profiles().cycleNextProfile();
            clampScroll();
            clampSettingsScroll();
            return;
        }

        if (button == 0 && inRect(mouseX, mouseY, hudX, hudY, hudW, hudH)) {
            DeostoneClientMod.profiles().saveActiveProfile();
            DeostoneClientMod.profiles().saveGlobal();
            this.minecraft.openScreen(new DeostoneHudEditorScreen(this));
            return;
        }

        if (button == 0 && inRect(mouseX, mouseY, cvX, cvY, cvW, cvH)) {
            DeostoneClientMod.profiles().global().cleanView = !DeostoneClientMod.profiles().global().cleanView;
            DeostoneClientMod.profiles().saveGlobal();
            return;
        }

        if (activeSettingsModule != null) {
            handleSettingsClick(mouseX, mouseY, button);
            return;
        }

        // Search box focus
        int searchX = panelX + 10;
        int searchY = panelY + 30;
        int searchW = panelW - 20;
        int searchH = 18;
        if (button == 0) {
            searchFocused = inRect(mouseX, mouseY, searchX, searchY, searchW, searchH);
        }

        // Category tabs
        int tabY = panelY + 54;
        int tabH = 18;
        int tabX = panelX + 10;
        ModuleCategory[] cats = ModuleCategory.values();
        int tabW = (panelW - 20 - (cats.length - 1) * 6) / cats.length;
        if (button == 0) {
            for (int i = 0; i < cats.length; i++) {
                int bx = tabX + i * (tabW + 6);
                if (inRect(mouseX, mouseY, bx, tabY, tabW, tabH)) {
                    selectedCategory = cats[i];
                    scrollOffset = 0;
                    rebuildFiltered();
                    return;
                }
            }
        }

        // Scrollable module cards (strictly clipped to viewport)
        int viewTop = listTop();
        int viewBottom = listBottom();
        if (mouseY < viewTop || mouseY >= viewBottom) {
            return;
        }

        int gridX = panelX + 10;
        int maxScroll = maxScroll();
        int cardAreaW = panelW - 20 - (maxScroll > 0 ? 6 : 0);
        int cardW = (cardAreaW - CARD_GAP) / COLS;

        ProfileConfig profile = DeostoneClientMod.profile();
        for (int i = 0; i < filtered.size(); i++) {
            ModuleDescriptor mod = filtered.get(i);
            int col = i % COLS;
            int row = i / COLS;
            int cx = gridX + col * (cardW + CARD_GAP);
            int cy = viewTop + row * (CARD_H + CARD_GAP) - scrollOffset;
            if (cy + CARD_H < viewTop || cy > viewBottom) {
                continue;
            }
            if (inRect(mouseX, mouseY, cx, cy, cardW, CARD_H)) {
                boolean locked = mod.isLocked();
                boolean enabled = !locked && mod.isEnabled(profile);
                String pill = locked ? "LOCKED" : (enabled ? "ON" : "OFF");
                int pillW = this.textRenderer.getWidth(pill) + 10;
                int pillX = cx + cardW - pillW - 7;
                int cfgW = 16;
                int cfgX = pillX - cfgW - 4;
                int cfgY = cy + 5;

                boolean clickedCfgBtn = button == 0 && mod.hasOptions() && inRect(mouseX, mouseY, cfgX, cfgY, cfgW, 13);
                if (clickedCfgBtn || (button == 1 && mod.hasOptions())) {
                    activeSettingsModule = mod;
                    settingsScrollOffset = 0;
                    searchFocused = false;
                    clampSettingsScroll();
                    return;
                }

                if (button == 0) {
                    mod.toggle(profile);
                    DeostoneClientMod.profiles().saveActiveProfile();
                }
                return;
            }
        }
    }

    private void handleSettingsClick(int mouseX, int mouseY, int button) {
        if (button != 0) {
            return;
        }
        ProfileConfig profile = DeostoneClientMod.profile();
        ModuleDescriptor mod = activeSettingsModule;

        int barY = panelY + 30;
        int backW = 54;
        int backH = 18;
        int backX = panelX + 10;
        if (inRect(mouseX, mouseY, backX, barY, backW, backH)) {
            activeSettingsModule = null;
            return;
        }

        boolean locked = mod.isLocked();
        boolean enabled = !locked && mod.isEnabled(profile);
        String pill = locked ? "LOCKED" : (enabled ? "ON" : "OFF");
        int pillW = this.textRenderer.getWidth(pill) + 14;
        int pillX = panelX + panelW - pillW - 10;
        int pillY = barY + 2;
        if (inRect(mouseX, mouseY, pillX, pillY, pillW, 14)) {
            mod.toggle(profile);
            DeostoneClientMod.profiles().saveActiveProfile();
            return;
        }

        int viewTop = settingsListTop();
        int viewBottom = listBottom();
        if (mouseY < viewTop || mouseY >= viewBottom) {
            return;
        }

        int maxScroll = maxSettingsScroll(profile);
        int rowX = panelX + 10;
        int rowW = panelW - 20 - (maxScroll > 0 ? 6 : 0);

        for (int i = 0; i < visibleOptions.size(); i++) {
            int ry = viewTop + i * (OPTION_ROW_H + OPTION_ROW_GAP) - settingsScrollOffset;
            if (ry + OPTION_ROW_H < viewTop || ry > viewBottom) {
                continue;
            }
            if (inRect(mouseX, mouseY, rowX, ry, rowW, OPTION_ROW_H)) {
                visibleOptions.get(i).activate(profile);
                DeostoneClientMod.profiles().saveActiveProfile();
                clampSettingsScroll();
                return;
            }
        }
    }

    @Override
    protected void keyPressed(char chr, int key) {
        if (key == Keyboard.KEY_RSHIFT) {
            this.minecraft.openScreen(null);
            return;
        }
        if (key == Keyboard.KEY_ESCAPE) {
            if (activeSettingsModule != null) {
                activeSettingsModule = null;
                return;
            }
            this.minecraft.openScreen(null);
            return;
        }
        if (activeSettingsModule != null) {
            return;
        }
        if (searchFocused) {
            if (key == Keyboard.KEY_BACK) {
                if (searchQuery.length() > 0) {
                    searchQuery.deleteCharAt(searchQuery.length() - 1);
                    scrollOffset = 0;
                    rebuildFiltered();
                }
            } else if (chr >= 32 && chr < 127 && searchQuery.length() < 32) {
                searchQuery.append(chr);
                scrollOffset = 0;
                rebuildFiltered();
            }
        }
    }

    private String[] wrapTwoLines(String text, int maxWidth) {
        if (text == null || text.isEmpty()) {
            return new String[]{"", ""};
        }
        if (this.textRenderer.getWidth(text) <= maxWidth) {
            return new String[]{text, ""};
        }
        String[] words = text.split(" ");
        StringBuilder line1 = new StringBuilder();
        int idx = 0;
        while (idx < words.length) {
            String candidate = line1.length() == 0 ? words[idx] : line1 + " " + words[idx];
            if (this.textRenderer.getWidth(candidate) <= maxWidth) {
                line1.setLength(0);
                line1.append(candidate);
                idx++;
            } else {
                break;
            }
        }
        if (line1.length() == 0) {
            return new String[]{this.textRenderer.trim(text, maxWidth), ""};
        }

        StringBuilder line2 = new StringBuilder();
        while (idx < words.length) {
            if (line2.length() > 0) {
                line2.append(' ');
            }
            line2.append(words[idx]);
            idx++;
        }
        String second = line2.toString();
        if (this.textRenderer.getWidth(second) > maxWidth) {
            int ellipsisW = this.textRenderer.getWidth("...");
            second = this.textRenderer.trim(second, Math.max(8, maxWidth - ellipsisW)) + "...";
        }
        return new String[]{line1.toString(), second};
    }

    private static boolean inRect(int mx, int my, int x, int y, int w, int h) {
        return mx >= x && mx < x + w && my >= y && my < y + h;
    }

    private static void drawBorderedRect(int x, int y, int w, int h, int fillCol, int borderCol) {
        fill(x, y, x + w, y + h, fillCol);
        fill(x, y, x + w, y + 1, borderCol);
        fill(x, y + h - 1, x + w, y + h, borderCol);
        fill(x, y, x + 1, y + h, borderCol);
        fill(x + w - 1, y, x + w, y + h, borderCol);
    }
}
