package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.UhcItemScaler;
import net.minecraft.client.Minecraft;
import net.minecraft.client.entity.particle.Particle;
import net.minecraft.entity.Entity;
import net.minecraft.entity.ItemEntity;
import net.minecraft.util.math.Box;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Entity.class)
public abstract class MixinEntityCamera {
    @Inject(method = "updateLocalPlayerCamera(FF)V", at = @At("HEAD"), cancellable = true)
    private void deostone$interceptFreelook(float yawDelta, float pitchDelta, CallbackInfo ci) {
        if ((Object) this == Minecraft.getInstance().player && DeostoneClientMod.perspective().isFreelookActive()) {
            DeostoneClientMod.perspective().onMouseDelta(yawDelta, pitchDelta);
            ci.cancel();
        }
    }

    @Inject(method = "getShape()Lnet/minecraft/util/math/Box;", at = @At("RETURN"), cancellable = true)
    private void deostone$expandUhcItemCullBox(CallbackInfoReturnable<Box> cir) {
        if (!UhcItemScaler.isInRenderEntities()) {
            return;
        }
        if ((Object) this instanceof ItemEntity itemEntity && UhcItemScaler.shouldScale(itemEntity)) {
            Box box = cir.getReturnValue();
            if (box != null && !box.isInvalid()) {
                double pad = 0.25d * UhcItemScaler.scaleFactor();
                cir.setReturnValue(box.grown(pad, pad, pad));
            }
        }
    }

    @Inject(method = "move(DDD)V", at = @At("HEAD"))
    private void deostone$skipParticlePhysics(double dx, double dy, double dz, CallbackInfo ci) {
        if ((Object) this instanceof Particle) {
            ProfileConfig profile = DeostoneClientMod.profile();
            if (profile.particleControls && profile.disableParticlePhysics) {
                ((Entity) (Object) this).noClip = true;
            }
        }
    }
}
