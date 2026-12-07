package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.client.render.entity.EntityRenderer;
import net.minecraft.client.render.entity.PrimedTntRenderer;
import net.minecraft.entity.PrimedTntEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(PrimedTntRenderer.class)
public abstract class MixinPrimedTntRenderer extends EntityRenderer<PrimedTntEntity> {
    @Unique
    private final StringBuilder deostone$fuseBuilder = new StringBuilder(12);

    protected MixinPrimedTntRenderer(EntityRenderDispatcher dispatcher) {
        super(dispatcher);
    }

    @Inject(method = "render(Lnet/minecraft/entity/PrimedTntEntity;DDDFF)V", at = @At("RETURN"))
    private void deostone$renderTntFuseTimer(
            PrimedTntEntity entity,
            double x,
            double y,
            double z,
            float yaw,
            float tickDelta,
            CallbackInfo ci
    ) {
        ProfileConfig profile = DeostoneClientMod.profile();
        if (!profile.hudVanillaCleanup || !profile.tntCountdownEnabled) {
            return;
        }
        float secs = Math.max(0.0f, ((float) entity.fuseTimer - tickDelta) / 20.0f);
        int tenths = Math.round(secs * 10.0f);
        int whole = tenths / 10;
        int frac = tenths % 10;

        deostone$fuseBuilder.setLength(0);
        if (secs < 1.0f) {
            deostone$fuseBuilder.append("\u00A7c");
        } else if (secs < 2.0f) {
            deostone$fuseBuilder.append("\u00A7e");
        } else {
            deostone$fuseBuilder.append("\u00A7a");
        }
        deostone$fuseBuilder.append(whole).append('.').append(frac).append('s');

        this.renderNameTag(entity, deostone$fuseBuilder.toString(), x, y, z, 64);
    }
}
