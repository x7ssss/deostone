package io.deostone.modern.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.renderer.ScreenEffectRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ScreenEffectRenderer.class)
public abstract class LowFireMixin {
    @Unique
    private static boolean deostone$pushedFirePose = false;

    @Inject(method = "submitFire", at = @At("HEAD"))
    private static void deostone$applyLowFire(
            PoseStack poseStack,
            SubmitNodeCollector collector,
            TextureAtlasSprite sprite,
            CallbackInfo ci
    ) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry != null && registry.isEnabled(ModuleRegistry.PVP_VISUALS)) {
            DeostoneModule mod = registry.get(ModuleRegistry.PVP_VISUALS);
            if (mod != null && mod.state().lowFire) {
                poseStack.pushPose();
                poseStack.translate(0.0f, -0.30f, 0.0f);
                deostone$pushedFirePose = true;
            }
        }
    }

    @Inject(method = "submitFire", at = @At("RETURN"))
    private static void deostone$restoreFirePose(
            PoseStack poseStack,
            SubmitNodeCollector collector,
            TextureAtlasSprite sprite,
            CallbackInfo ci
    ) {
        if (deostone$pushedFirePose) {
            poseStack.popPose();
            deostone$pushedFirePose = false;
        }
    }
}
