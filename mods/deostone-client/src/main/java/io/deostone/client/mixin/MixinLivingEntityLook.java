package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.entity.living.player.LocalClientPlayerEntity;
import net.minecraft.entity.Entity;
import net.minecraft.entity.living.LivingEntity;
import net.minecraft.util.math.Vec3d;
import net.minecraft.world.World;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * Patches MC-67665: {@code LocalClientPlayerEntity} uses current pitch/yaw directly
 * instead of {@code LivingEntity}'s tick-interpolated look vector, with zero packet mutation.
 */
@Mixin(LivingEntity.class)
public abstract class MixinLivingEntityLook extends Entity {
    protected MixinLivingEntityLook(World world) {
        super(world);
    }

    @Inject(method = "getRotationVector(F)Lnet/minecraft/util/math/Vec3d;", at = @At("HEAD"), cancellable = true)
    private void deostone$mouseDelayFix(float tickDelta, CallbackInfoReturnable<Vec3d> cir) {
        if ((Object) this instanceof LocalClientPlayerEntity && DeostoneClientMod.profile().mouseDelayFix) {
            cir.setReturnValue(this.getRotationVector(this.pitch, this.yaw));
        }
    }
}
