package io.deostone.modern;

import com.mojang.blaze3d.platform.InputConstants;
import io.deostone.modern.config.ProfileConfig;
import io.deostone.modern.hud.HudRenderer;
import io.deostone.modern.hud.KeystrokesOverlay;
import io.deostone.modern.mixin.KeyMappingAccessor;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import io.deostone.modern.qol.UnfocusedAudioController;
import io.deostone.modern.ui.ClickGuiScreen;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.rendering.v1.hud.HudElementRegistry;
import net.minecraft.client.CameraType;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.resources.Identifier;

public final class DeostoneModernClient implements ClientModInitializer {
    private static ModuleRegistry registry;
    private static HudRenderer hudRenderer;

    private boolean rightShiftWasDown = false;
    private boolean sprintKeyWasDown = false;
    private boolean wasPhysicalSneakDown = false;
    private boolean wasToggleSneakActive = false;
    private boolean snaplookActive = false;

    @Override
    public void onInitializeClient() {
        ProfileConfig config = ProfileConfig.load("default");
        registry = new ModuleRegistry(config);
        hudRenderer = new HudRenderer(registry);

        HudElementRegistry.addLast(
                Identifier.fromNamespaceAndPath("deostone", "hud"),
                graphics -> hudRenderer.renderInGame(graphics)
        );

        ClientTickEvents.END_CLIENT_TICK.register(this::onClientTick);

        ClientPlayConnectionEvents.JOIN.register((handler, sender, client) -> {
            ServerData server = client.getCurrentServer();
            registry.policyGate().onJoinServer(server != null ? server.ip : "", client);
        });

        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            registry.policyGate().onDisconnect();
            snaplookActive = false;
        });
    }

    public static ModuleRegistry registry() {
        return registry;
    }

    private void onClientTick(Minecraft mc) {
        if (mc.getWindow() == null) {
            return;
        }
        hudRenderer.onClientTick(mc);
        UnfocusedAudioController.sync(mc, registry, mc.getWindow().isFocused() && !mc.getWindow().isIconified());

        // Right-Shift opens ClickGUI when no screen is open
        boolean rightShiftDown = InputConstants.isKeyDown(InputConstants.KEY_RSHIFT);
        if (rightShiftDown && !rightShiftWasDown && mc.gui.screen() == null) {
            mc.gui.setScreen(new ClickGuiScreen(registry, hudRenderer));
        }
        rightShiftWasDown = rightShiftDown;

        // Zoom (Hold C) - only active when no GUI is open
        boolean zoomDown = mc.gui.screen() == null && InputConstants.isKeyDown(InputConstants.KEY_C);
        registry.setZoomHeld(zoomDown);

        // SnapLook (Hold V by default, configurable) - instant third-person rear view
        DeostoneModule snapMod = registry.get(ModuleRegistry.SNAPLOOK);
        if (mc.player != null && mc.gui.screen() == null && snapMod != null && registry.isEnabled(ModuleRegistry.SNAPLOOK)) {
            int key = snapMod.state().snaplookKey > 0 ? snapMod.state().snaplookKey : InputConstants.KEY_V;
            boolean down = InputConstants.isKeyDown(key);
            if (down && !snaplookActive) {
                snaplookActive = true;
                mc.options.setCameraType(CameraType.THIRD_PERSON_BACK);
            } else if (!down && snaplookActive) {
                snaplookActive = false;
                mc.options.setCameraType(CameraType.FIRST_PERSON);
            }
        } else if (snaplookActive) {
            snaplookActive = false;
            mc.options.setCameraType(CameraType.FIRST_PERSON);
        }

        // GUI-safe Toggle Sprint
        DeostoneModule sprintMod = registry.get(ModuleRegistry.TOGGLE_SPRINT);
        if (mc.player != null && mc.gui.screen() == null && sprintMod != null && sprintMod.isEnabled()) {
            boolean sprintDown = mc.options.keySprint.isDown();
            if (sprintDown && !sprintKeyWasDown) {
                registry.toggleSprint();
            }
            sprintKeyWasDown = sprintDown;

            if (registry.isSprintToggled() && mc.player.input.hasForwardImpulse() && !mc.player.isShiftKeyDown()) {
                mc.player.setSprinting(true);
            }
        } else {
            sprintKeyWasDown = false;
        }

        // GUI-safe Toggle Sneak with physical key rising-edge detection
        boolean toggleSneakActive = mc.player != null && sprintMod != null && sprintMod.isEnabled() && sprintMod.state().toggleSneak;
        if (toggleSneakActive) {
            wasToggleSneakActive = true;
            if (mc.options.toggleCrouch().get()) {
                mc.options.toggleCrouch().set(false);
            }
            if (mc.gui.screen() == null) {
                boolean physicalDown = isKeyMappingPhysicallyDown(mc, mc.options.keyShift);
                if (physicalDown && !wasPhysicalSneakDown) {
                    registry.toggleSneak();
                }
                wasPhysicalSneakDown = physicalDown;
            } else {
                wasPhysicalSneakDown = false;
                mc.options.keyShift.setDown(false);
            }
        } else {
            if (wasToggleSneakActive) {
                wasToggleSneakActive = false;
                registry.setSneakToggled(false);
                mc.options.keyShift.setDown(false);
            }
            wasPhysicalSneakDown = false;
        }
    }

    private static boolean isKeyMappingPhysicallyDown(Minecraft mc, KeyMapping mapping) {
        InputConstants.Key bound = ((KeyMappingAccessor) mapping).deostone$getKey();
        if (bound.getType() == InputConstants.Type.MOUSE) {
            return KeystrokesOverlay.isMouseDown(bound.getValue());
        }
        if (bound.getType() == InputConstants.Type.KEYBOARD && bound.getValue() != InputConstants.UNKNOWN.getValue()) {
            return InputConstants.isKeyDown(bound.getValue());
        }
        return false;
    }
}
