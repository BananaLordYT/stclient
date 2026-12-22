package dev.stclient.social.mc.mixin;

import dev.stclient.social.mc.McGfx;
import dev.stclient.social.ui.Overlay;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Gui;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** Message pop-ups while playing. */
@Mixin(Gui.class)
public abstract class GuiMixin {
    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void stclient$render(GuiGraphicsExtractor g, DeltaTracker delta, CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        Minecraft mc = Minecraft.getInstance();
        if (mc.screen != null || mc.options.hideGui) return;
        Overlay.render(new McGfx(g), g.guiWidth(), g.guiHeight(), false);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
