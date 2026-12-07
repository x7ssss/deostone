package io.deostone.client.modules;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.client.entity.living.player.LocalClientPlayerEntity;
import net.minecraft.client.options.KeyBinding;

/**
 * Persistent ToggleSprint + optional ToggleSneak that strictly force-unshifts
 * whenever any {@code Screen} opens so players are never stuck crouching in menus.
 */
public final class ToggleSprintManager {
    private boolean sprintToggled = false;
    private boolean sneakToggled = false;
    private boolean forcedGuiRelease = false;

    public void onGuiOpened() {
        clearSneak();
    }

    public void clearSneak() {
        sneakToggled = false;
        Minecraft mc = Minecraft.getInstance();
        if (mc.options != null && mc.options.sneakKey != null) {
            KeyBinding.set(mc.options.sneakKey.getKeyCode(), false);
            forcedGuiRelease = true;
        }
    }

    public void tick(Minecraft mc) {
        if (mc.options == null) {
            return;
        }
        ProfileConfig profile = DeostoneClientMod.profile();

        if (mc.screen != null) {
            if (sneakToggled || !forcedGuiRelease) {
                clearSneak();
            }
            return;
        }
        forcedGuiRelease = false;

        if (profile.toggleSprint && mc.options.sprintKey != null) {
            while (mc.options.sprintKey.consumeClick()) {
                sprintToggled = !sprintToggled;
            }
        } else if (!profile.toggleSprint) {
            sprintToggled = false;
        }

        if (profile.toggleSneak && mc.options.sneakKey != null) {
            while (mc.options.sneakKey.consumeClick()) {
                sneakToggled = !sneakToggled;
            }
            KeyBinding.set(mc.options.sneakKey.getKeyCode(), sneakToggled);
        } else if (sneakToggled) {
            clearSneak();
        }
    }

    public void tickPlayer(LocalClientPlayerEntity player) {
        Minecraft mc = Minecraft.getInstance();
        if (mc.screen != null) {
            return;
        }
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.toggleSprint && sprintToggled) {
            if (player.input != null && player.input.movementForward > 0.0f && !player.isSneaking()) {
                player.setSprinting(true);
            }
        }
    }

    public boolean isSprintToggled() {
        return sprintToggled;
    }

    public boolean isSneakToggled() {
        return sneakToggled;
    }
}
