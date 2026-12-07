package io.deostone.client.modules;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.compliance.ServerComplianceEngine;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.client.options.KeyBinding;

/**
 * Perspective suite: Snaplook (hold V for F5 back view) and compliance-gated
 * Freelook (hold Left Alt for camera orbit without player rotation mutation).
 */
public final class PerspectiveManager {
    private boolean snaplookActive = false;
    private int savedSnaplookPerspective = 0;

    private boolean freelookActive = false;
    private int savedFreelookPerspective = 0;
    private float cameraYaw = 0.0f;
    private float cameraPitch = 0.0f;

    public void tick(Minecraft mc, KeyBinding snaplookKey, KeyBinding freelookKey) {
        if (mc.options == null || mc.player == null) {
            forceDisableAll(mc);
            return;
        }

        if (mc.screen != null) {
            forceDisableAll(mc);
            return;
        }

        ProfileConfig profile = DeostoneClientMod.profile();
        boolean freelookAllowed = profile.freelook
                && !DeostoneClientMod.compliance().isModuleLocked(ServerComplianceEngine.MOD_FREELOOK);

        // Freelook takes priority over Snaplook if both are pressed.
        boolean freelookHeld = freelookAllowed && freelookKey.isPressed();
        if (freelookHeld && !freelookActive) {
            if (snaplookActive) {
                endSnaplook(mc);
            }
            freelookActive = true;
            savedFreelookPerspective = mc.options.perspective;
            mc.options.perspective = 1;
            cameraYaw = mc.player.yaw;
            cameraPitch = mc.player.pitch;
        } else if (!freelookHeld && freelookActive) {
            endFreelook(mc);
        }

        if (freelookActive) {
            return;
        }

        boolean snaplookHeld = profile.snaplook && snaplookKey.isPressed();
        if (snaplookHeld && !snaplookActive) {
            snaplookActive = true;
            savedSnaplookPerspective = mc.options.perspective;
            mc.options.perspective = 1;
        } else if (!snaplookHeld && snaplookActive) {
            endSnaplook(mc);
        }
    }

    public void onMouseDelta(float yawDelta, float pitchDelta) {
        if (!freelookActive) {
            return;
        }
        cameraYaw = (float) (cameraYaw + yawDelta * 0.15d);
        float nextPitch = (float) (cameraPitch - pitchDelta * 0.15d);
        if (nextPitch > 90.0f) {
            nextPitch = 90.0f;
        } else if (nextPitch < -90.0f) {
            nextPitch = -90.0f;
        }
        cameraPitch = nextPitch;
    }

    public boolean isFreelookActive() {
        return freelookActive;
    }

    public float cameraYaw() {
        return cameraYaw;
    }

    public float cameraPitch() {
        return cameraPitch;
    }

    public void forceDisableFreelook() {
        endFreelook(Minecraft.getInstance());
    }

    private void forceDisableAll(Minecraft mc) {
        endFreelook(mc);
        endSnaplook(mc);
    }

    private void endSnaplook(Minecraft mc) {
        if (snaplookActive) {
            snaplookActive = false;
            if (mc.options != null) {
                mc.options.perspective = savedSnaplookPerspective;
            }
        }
    }

    private void endFreelook(Minecraft mc) {
        if (freelookActive) {
            freelookActive = false;
            if (mc.options != null) {
                mc.options.perspective = savedFreelookPerspective;
            }
        }
    }
}
