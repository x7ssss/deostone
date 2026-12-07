package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ClientPresets;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.client.render.block.entity.BlockEntityRenderDispatcher;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(BlockEntityRenderDispatcher.class)
public abstract class MixinBlockEntityRenderDispatcher {
    @Redirect(
            method = "render(Lnet/minecraft/block/entity/BlockEntity;FI)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/block/entity/BlockEntity;getSquaredViewDistance()D"
            )
    )
    private double deostone$capBlockEntityDistance(BlockEntity blockEntity) {
        double vanillaDistSq = blockEntity.getSquaredViewDistance();
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.entityDetailLimits) {
            return vanillaDistSq;
        }
        double maxDist = ClientPresets.normalizeTileEntityDistance(profile.tileEntityMaxDistance);
        return Math.min(vanillaDistSq, maxDist * maxDist);
    }
}
