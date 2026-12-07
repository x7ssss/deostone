package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.modules.PerspectiveManager;
import net.minecraft.client.Minecraft;
import net.minecraft.client.options.GameOptions;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.entity.Entity;
import net.minecraft.entity.living.LivingEntity;
import net.minecraft.entity.living.effect.StatusEffect;
import net.minecraft.entity.living.effect.StatusEffectInstance;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(GameRenderer.class)
public abstract class MixinGameRenderer {
    @Shadow
    private Minecraft minecraft;

    @Shadow
    private boolean lightMapDirty;

    @Redirect(
            method = "transformCamera(F)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/entity/Entity;getEyeHeight()F"
            )
    )
    private float deostone$smoothSneakEyeHeight(Entity camera) {
        return DeostoneClientMod.oldAnimations().smoothedEyeHeight(camera);
    }

    @Unique
    private boolean deostone$swappedCamera = false;
    @Unique
    private float deostone$savedYaw;
    @Unique
    private float deostone$savedLastYaw;
    @Unique
    private float deostone$savedPitch;
    @Unique
    private float deostone$savedLastPitch;
    @Unique
    private boolean deostone$lastFullbrightActive = false;

    @Inject(method = "transformCamera(F)V", at = @At("HEAD"))
    private void deostone$applyFreelookCamera(float tickDelta, CallbackInfo ci) {
        PerspectiveManager perspective = DeostoneClientMod.perspective();
        Entity camera = this.minecraft.getCamera();
        if (perspective.isFreelookActive() && camera != null) {
            this.deostone$savedYaw = camera.yaw;
            this.deostone$savedLastYaw = camera.lastYaw;
            this.deostone$savedPitch = camera.pitch;
            this.deostone$savedLastPitch = camera.lastPitch;

            float camYaw = perspective.cameraYaw();
            float camPitch = perspective.cameraPitch();
            camera.yaw = camYaw;
            camera.lastYaw = camYaw;
            camera.pitch = camPitch;
            camera.lastPitch = camPitch;
            this.deostone$swappedCamera = true;
        }
    }

    @Inject(method = "transformCamera(F)V", at = @At("RETURN"))
    private void deostone$restoreFreelookCamera(float tickDelta, CallbackInfo ci) {
        if (this.deostone$swappedCamera) {
            this.deostone$swappedCamera = false;
            Entity camera = this.minecraft.getCamera();
            if (camera != null) {
                camera.yaw = this.deostone$savedYaw;
                camera.lastYaw = this.deostone$savedLastYaw;
                camera.pitch = this.deostone$savedPitch;
                camera.lastPitch = this.deostone$savedLastPitch;
            }
        }
    }

    @ModifyArg(
            method = "applyHurtCam(F)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/platform/GlStateManager;rotatef(FFFF)V"
            ),
            index = 0
    )
    private float deostone$scaleHurtCam(float angle) {
        if (DeostoneClientMod.profile().clearVisuals && DeostoneClientMod.profile().clearVisualsReducedHurtCam) {
            return angle * 0.25f;
        }
        return angle;
    }

    @Inject(method = "getFov(FZ)F", at = @At("RETURN"), cancellable = true)
    private void deostone$applyZoomFov(float tickDelta, boolean changingFov, CallbackInfoReturnable<Float> cir) {
        if (!changingFov) {
            return;
        }
        float divisor = DeostoneClientMod.zoom().updateAndGetDivisor();
        if (divisor > 1.001f) {
            cir.setReturnValue(cir.getReturnValueF() / divisor);
        }
    }

    @Redirect(
            method = "render(FJ)V",
            at = @At(
                    value = "FIELD",
                    target = "Lnet/minecraft/client/options/GameOptions;mouseSensitivity:F",
                    opcode = Opcodes.GETFIELD
            )
    )
    private float deostone$scaleZoomSensitivity(GameOptions options) {
        return DeostoneClientMod.zoom().scaleSensitivity(options.mouseSensitivity);
    }

    @Inject(method = "tickLightMap()V", at = @At("HEAD"))
    private void deostone$syncFullbrightDirtyFlag(CallbackInfo ci) {
        boolean active = DeostoneClientMod.fullbright().isBoostActive(DeostoneClientMod.profile().fullbright);
        if (active != this.deostone$lastFullbrightActive) {
            this.deostone$lastFullbrightActive = active;
            this.lightMapDirty = true;
        }
    }

    @Redirect(
            method = "updateLightMap(F)V",
            at = @At(
                    value = "FIELD",
                    target = "Lnet/minecraft/client/options/GameOptions;gamma:F",
                    opcode = Opcodes.GETFIELD
            )
    )
    private float deostone$boostFullbrightGamma(GameOptions options) {
        if (DeostoneClientMod.fullbright().isBoostActive(DeostoneClientMod.profile().fullbright)) {
            return 15.0f;
        }
        return options.gamma;
    }

    @Inject(method = "getNightVisionScale(Lnet/minecraft/entity/living/LivingEntity;F)F", at = @At("HEAD"), cancellable = true)
    private void deostone$smoothNightVisionFade(LivingEntity entity, float tickDelta, CallbackInfoReturnable<Float> cir) {
        if (!DeostoneClientMod.profile().fullbright || entity == null) {
            return;
        }
        StatusEffectInstance inst = entity.getEffectInstance(StatusEffect.NIGHTVISION);
        if (inst == null) {
            return;
        }
        int duration = inst.getDuration();
        if (duration > 200) {
            cir.setReturnValue(1.0f);
        } else {
            float fade = Math.max(0.0f, Math.min(1.0f, ((float) duration - tickDelta) / 200.0f));
            cir.setReturnValue(fade);
        }
    }

    @Inject(method = "renderSnowAndRain(F)V", at = @At("HEAD"), cancellable = true)
    private void deostone$cancelWeatherRender(float tickDelta, CallbackInfo ci) {
        if (DeostoneClientMod.profile().timeWeatherChanger && DeostoneClientMod.profile().disableWeather) {
            ci.cancel();
        }
    }

    @Inject(method = "tickRain()V", at = @At("HEAD"), cancellable = true)
    private void deostone$cancelWeatherTick(CallbackInfo ci) {
        if (DeostoneClientMod.profile().timeWeatherChanger && DeostoneClientMod.profile().disableWeather) {
            ci.cancel();
        }
    }
}
