package io.deostone.client;

import io.deostone.client.compliance.ServerComplianceEngine;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.config.ProfileManager;
import io.deostone.client.gui.DeostoneClickGui;
import io.deostone.client.hud.HudCombatStatusRenderer;
import io.deostone.client.hud.HudKeystrokesRenderer;
import io.deostone.client.hud.HudTelemetryRenderer;
import io.deostone.client.hud.UhcBorderHud;
import io.deostone.client.modules.FullbrightManager;
import io.deostone.client.modules.OldAnimationsManager;
import io.deostone.client.modules.PerspectiveManager;
import io.deostone.client.modules.ToggleSprintManager;
import io.deostone.client.modules.ZoomManager;
import net.minecraft.client.Minecraft;
import net.minecraft.client.options.KeyBinding;
import net.minecraft.client.options.ServerListEntry;
import net.ornithemc.osl.entrypoints.api.client.ClientModInitializer;
import net.ornithemc.osl.keybinds.api.KeyBindingEvents;
import net.ornithemc.osl.lifecycle.api.client.MinecraftClientEvents;
import net.ornithemc.osl.networking.api.client.ClientConnectionEvents;
import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.Logger;
import org.lwjgl.input.Keyboard;

/**
 * Ornithe 1.8.9 Gen2 client entrypoint for Deostone Client.
 */
public final class DeostoneClientMod implements ClientModInitializer {
    public static final String MOD_ID = "deostone-client";
    public static final Logger LOGGER = LogManager.getLogger(MOD_ID);

    private static ProfileManager profileManager;
    private static final ServerComplianceEngine COMPLIANCE = new ServerComplianceEngine();
    private static final ToggleSprintManager TOGGLE_SPRINT = new ToggleSprintManager();
    private static final PerspectiveManager PERSPECTIVE = new PerspectiveManager();
    private static final ZoomManager ZOOM = new ZoomManager();
    private static final FullbrightManager FULLBRIGHT = new FullbrightManager();
    private static final OldAnimationsManager OLD_ANIMATIONS = new OldAnimationsManager();
    private static final HudTelemetryRenderer TELEMETRY_HUD = new HudTelemetryRenderer();
    private static final HudCombatStatusRenderer COMBAT_STATUS_HUD = new HudCombatStatusRenderer();
    private static final HudKeystrokesRenderer KEYSTROKES_HUD = new HudKeystrokesRenderer();
    private static final UhcBorderHud UHC_BORDER_HUD = new UhcBorderHud();

    private static KeyBinding menuKey;
    private static KeyBinding snaplookKey;
    private static KeyBinding freelookKey;
    private static KeyBinding zoomKey;

    @Override
    public void initClient() {
        KeyBindingEvents.REGISTER_KEYBINDS.register(registry -> {
            menuKey = registry.register("Deostone Menu", Keyboard.KEY_RSHIFT, "Deostone Client");
            snaplookKey = registry.register("Snaplook", Keyboard.KEY_V, "Deostone Client");
            freelookKey = registry.register("Freelook", Keyboard.KEY_LMENU, "Deostone Client");
            zoomKey = registry.register("Zoom", Keyboard.KEY_C, "Deostone Client");
        });

        MinecraftClientEvents.START.register(minecraft -> {
            profileManager = new ProfileManager(minecraft.gameDir.toPath());
            profileManager.load();
            LOGGER.info("Deostone Client initialized (active profile: {}, ceraLoaded: {})",
                    profileManager.activeProfile().id, FULLBRIGHT.isCeraShadersLoaded());
        });

        MinecraftClientEvents.TICK_START.register(minecraft -> {
            if (profileManager == null) {
                return;
            }
            if (menuKey != null) {
                while (menuKey.consumeClick()) {
                    if (minecraft.screen == null) {
                        minecraft.openScreen(new DeostoneClickGui());
                    }
                }
            }
            TOGGLE_SPRINT.tick(minecraft);
            ZOOM.tick(minecraft, zoomKey);
            if (snaplookKey != null && freelookKey != null) {
                PERSPECTIVE.tick(minecraft, snaplookKey, freelookKey);
            }
        });

        MinecraftClientEvents.STOP.register(minecraft -> {
            if (profileManager != null) {
                profileManager.saveGlobal();
                profileManager.saveActiveProfile();
            }
        });

        ClientConnectionEvents.PLAY_READY.register(ctx -> {
            ServerListEntry entry = Minecraft.getInstance().getCurrentServerEntry();
            if (entry != null && entry.ip != null) {
                COMPLIANCE.onServerConnect(entry.ip);
            } else {
                COMPLIANCE.onServerDisconnect();
            }
        });

        ClientConnectionEvents.DISCONNECT.register(minecraft -> {
            COMPLIANCE.onServerDisconnect();
            PERSPECTIVE.forceDisableFreelook();
            ZOOM.reset();
            OLD_ANIMATIONS.reset();
        });
    }

    public static ProfileManager profiles() {
        if (profileManager == null) {
            profileManager = new ProfileManager(Minecraft.getInstance().gameDir.toPath());
            profileManager.load();
        }
        return profileManager;
    }

    public static ProfileConfig profile() {
        return profiles().activeProfile();
    }

    public static ServerComplianceEngine compliance() {
        return COMPLIANCE;
    }

    public static ToggleSprintManager toggleSprint() {
        return TOGGLE_SPRINT;
    }

    public static PerspectiveManager perspective() {
        return PERSPECTIVE;
    }

    public static ZoomManager zoom() {
        return ZOOM;
    }

    public static FullbrightManager fullbright() {
        return FULLBRIGHT;
    }

    public static OldAnimationsManager oldAnimations() {
        return OLD_ANIMATIONS;
    }

    public static HudTelemetryRenderer telemetry() {
        return TELEMETRY_HUD;
    }

    public static HudCombatStatusRenderer combatStatus() {
        return COMBAT_STATUS_HUD;
    }

    public static HudKeystrokesRenderer keystrokes() {
        return KEYSTROKES_HUD;
    }

    public static UhcBorderHud uhcBorderHud() {
        return UHC_BORDER_HUD;
    }
}
