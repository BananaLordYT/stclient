package dev.stclient.social.mc.mixin;

import dev.stclient.social.mc.McGfx;
import dev.stclient.social.mc.McScreen;
import dev.stclient.social.mc.Title;
import dev.stclient.social.ui.Overlay;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(TitleScreen.class)
public abstract class TitleScreenMixin extends Screen {
    @Unique private Button stclient$button;

    protected TitleScreenMixin(Component title) { super(title); }

    @Inject(method = "init", at = @At("TAIL"))
    private void stclient$init(CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        stclient$button = null;
        int[] r = Title.place(children(), width);
        if (r == null) return;
        Screen self = this;
        stclient$button = Button.builder(Component.literal(dev.stclient.social.ui.TitleLayout.label(r[2], r[3])), b -> minecraft.gui.setScreen(new McScreen(self, null))).bounds(r[0], r[1], r[2], r[3]).build();
        addRenderableWidget(stclient$button);
        Title.button = stclient$button;
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}

    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void stclient$render(GuiGraphicsExtractor g, CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        int mx = g.mouseX(), my = g.mouseY();
        McGfx gfx = new McGfx(g);
        Button b = stclient$button;
        if (b != null && b.isVisible()) {
            int s = Math.min(16, b.getHeight() - 4);
            gfx.logo(dev.stclient.social.ui.TitleLayout.logoX(b.getX(), b.getWidth(), b.getHeight(), s), b.getY() + (b.getHeight() - s) / 2, s);
            Overlay.badge(gfx, b.getX(), b.getY(), b.getWidth());
            if (b.isHovered()) g.setTooltipForNextFrame(font, Component.literal(Overlay.tooltip()), mx, my);
        }
        Overlay.render(gfx, width, height, true);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}

    @Inject(method = "mouseClicked", at = @At("HEAD"), cancellable = true)
    private void stclient$click(MouseButtonEvent e, boolean doubleClick, CallbackInfoReturnable<Boolean> cir) { if (dev.stclient.social.Social.broken) return; try {
        String chat = Overlay.click(e.x(), e.y());
        if (chat != null) { minecraft.gui.setScreen(new McScreen(this, chat)); cir.setReturnValue(true); }
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
