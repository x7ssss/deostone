package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
public abstract class PotionIconsMixin {
    @Inject(method = "extractEffects", at = @At("HEAD"), cancellable = true)
    private void deostone$hideVanillaStatusIcons(
            GuiGraphicsExtractor graphics,
            CallbackInfo ci
    ) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.POTION_STATUS)) {
            return;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.POTION_STATUS);
        if (mod != null && mod.state().potionHideVanillaIcons) {
            ci.cancel();
        }
    }
}
