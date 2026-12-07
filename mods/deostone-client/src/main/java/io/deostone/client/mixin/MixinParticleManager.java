package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ClientPresets;
import net.minecraft.block.state.BlockState;
import net.minecraft.client.ParticleManager;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Direction;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.util.List;

@Mixin(ParticleManager.class)
public abstract class MixinParticleManager {
    @Redirect(
            method = "add(Lnet/minecraft/client/entity/particle/Particle;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Ljava/util/List;size()I"
            )
    )
    private int deostone$enforceParticleCap(List<?> list) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.particleControls) {
            return list.size();
        }
        int cap = ClientPresets.particleCapForPreset(profile.maxParticlesPreset);
        if (cap <= 0) {
            // Unlimited mode: return 0 so vanilla never trims at 4000.
            return 0;
        }
        int size = list.size();
        while (size > cap && !list.isEmpty()) {
            list.remove(0);
            size--;
        }
        return size >= cap ? 4000 : 0;
    }

    @Inject(
            method = "addBlockMiningParticles(Lnet/minecraft/util/math/BlockPos;Lnet/minecraft/block/state/BlockState;)V",
            at = @At("HEAD"),
            cancellable = true
    )
    private void deostone$hideBlockBreakParticles(BlockPos pos, BlockState state, CallbackInfo ci) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.particleControls && profile.disableBlockBreakParticles) {
            ci.cancel();
        }
    }

    @Inject(
            method = "addBlockMiningParticles(Lnet/minecraft/util/math/BlockPos;Lnet/minecraft/util/math/Direction;)V",
            at = @At("HEAD"),
            cancellable = true
    )
    private void deostone$hideBlockMiningParticles(BlockPos pos, Direction face, CallbackInfo ci) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.particleControls && profile.disableBlockBreakParticles) {
            ci.cancel();
        }
    }
}
