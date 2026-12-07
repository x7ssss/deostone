package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.gui.DeostoneHudEditorScreen;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GameGui;
import net.minecraft.client.gui.GuiElement;
import net.minecraft.client.render.TextRenderer;
import net.minecraft.client.render.Window;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(GameGui.class)
public abstract class MixinGameGui {
    @Shadow
    @Final
    private Minecraft minecraft;

    @Inject(method = "render(F)V", at = @At("RETURN"))
    private void deostone$renderHud(float tickDelta, CallbackInfo ci) {
        if (this.minecraft.options.hideGui
                || DeostoneClientMod.profiles().global().cleanView
                || this.minecraft.screen instanceof DeostoneHudEditorScreen) {
            return;
        }
        Window window = new Window(this.minecraft);
        DeostoneClientMod.telemetry().render(this.minecraft, window);
        DeostoneClientMod.combatStatus().render(this.minecraft, window);
        DeostoneClientMod.uhcBorderHud().render(this.minecraft, window);
        DeostoneClientMod.keystrokes().render(this.minecraft, window);
    }

    @Redirect(
            method = "renderScoreboardObjective(Lnet/minecraft/scoreboard/ScoreboardObjective;Lnet/minecraft/client/render/Window;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/TextRenderer;getWidth(Ljava/lang/String;)I",
                    ordinal = 1
            )
    )
    private int deostone$trimHiddenScoreNumberWidth(TextRenderer textRenderer, String text) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hudVanillaCleanup && profile.hideScoreboardNumbers && text != null) {
            int idx = text.lastIndexOf(": \u00A7c");
            if (idx >= 0) {
                return textRenderer.getWidth(text.substring(0, idx)) + 2;
            }
        }
        return textRenderer.getWidth(text);
    }

    @Redirect(
            method = "renderScoreboardObjective(Lnet/minecraft/scoreboard/ScoreboardObjective;Lnet/minecraft/client/render/Window;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/TextRenderer;draw(Ljava/lang/String;III)I",
                    ordinal = 1
            )
    )
    private int deostone$hideRedScoreboardNumbers(TextRenderer textRenderer, String text, int x, int y, int color) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hudVanillaCleanup && profile.hideScoreboardNumbers) {
            return 0;
        }
        return textRenderer.draw(text, x, y, color);
    }

    @Redirect(
            method = "renderScoreboardObjective(Lnet/minecraft/scoreboard/ScoreboardObjective;Lnet/minecraft/client/render/Window;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/gui/GameGui;fill(IIIII)V"
            )
    )
    private void deostone$cleanScoreboardBg(int x1, int y1, int x2, int y2, int color) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (profile.hudVanillaCleanup && profile.cleanScoreboardBackground) {
            int replaced = (color == 1610612736) ? 0x6B111113 : 0x59111113;
            GuiElement.fill(x1, y1, x2, y2, replaced);
            return;
        }
        GuiElement.fill(x1, y1, x2, y2, color);
    }
}
