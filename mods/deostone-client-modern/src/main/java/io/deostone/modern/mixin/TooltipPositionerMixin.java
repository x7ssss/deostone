package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import io.deostone.modern.qol.TooltipScrollState;
import net.minecraft.client.gui.screens.inventory.tooltip.DefaultTooltipPositioner;
import org.joml.Vector2i;
import org.joml.Vector2ic;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(DefaultTooltipPositioner.class)
public abstract class TooltipPositionerMixin {
    @Inject(method = "positionTooltip(IIIIII)Lorg/joml/Vector2ic;", at = @At("RETURN"))
    private void deostone$applyScrollableTooltipOffset(
            int screenWidth,
            int screenHeight,
            int mouseX,
            int mouseY,
            int tooltipWidth,
            int tooltipHeight,
            CallbackInfoReturnable<Vector2ic> cir
    ) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.SCROLLABLE_TOOLTIPS)) {
            return;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.SCROLLABLE_TOOLTIPS);
        if (mod == null) {
            return;
        }
        if (cir.getReturnValue() instanceof Vector2i pos) {
            TooltipScrollState.adjustPosition(
                    pos,
                    screenWidth,
                    screenHeight,
                    tooltipWidth,
                    tooltipHeight,
                    mod.state().tooltipPrioritizeTop
            );
        }
    }
}
