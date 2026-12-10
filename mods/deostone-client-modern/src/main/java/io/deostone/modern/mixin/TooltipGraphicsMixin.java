package io.deostone.modern.mixin;

import io.deostone.modern.qol.TooltipScrollState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.tooltip.ClientTooltipComponent;
import net.minecraft.client.gui.screens.inventory.tooltip.ClientTooltipPositioner;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.util.List;

@Mixin(GuiGraphicsExtractor.class)
public abstract class TooltipGraphicsMixin {
    @Inject(method = "tooltip", at = @At("HEAD"))
    private void deostone$trackTooltipRender(
            Font font,
            List<ClientTooltipComponent> components,
            int x,
            int y,
            ClientTooltipPositioner positioner,
            Identifier background,
            int maxWidth,
            CallbackInfo ci
    ) {
        Minecraft mc = Minecraft.getInstance();
        TooltipScrollState.onTooltipRender(
                mc != null ? mc.gui.screen() : null,
                font,
                components,
                background
        );
    }
}
