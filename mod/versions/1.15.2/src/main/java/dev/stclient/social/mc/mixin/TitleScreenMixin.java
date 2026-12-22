package dev.stclient.social.mc.mixin;

import dev.stclient.social.mc.McGfx;
import dev.stclient.social.mc.McScreen;
import dev.stclient.social.mc.Title;
import dev.stclient.social.ui.Overlay;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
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
        stclient$button = new Button(r[0], r[1], r[2], r[3], dev.stclient.social.ui.TitleLayout.label(r[2], r[3]), b -> minecraft.setScreen(new McScreen(self, null)));
        addButton(stclient$button);
        Title.button = stclient$button;
        Title.buttonH = r[3];
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}

    @Inject(method = "render", at = @At("TAIL"))
    private void stclient$render(int mx, int my, float delta, CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        McGfx gfx = new McGfx();
        Button b = stclient$button;
        if (b != null && b.visible) {
            int s = Math.min(16, Title.buttonH - 4);
            gfx.logo(dev.stclient.social.ui.TitleLayout.logoX(b.x, b.getWidth(), Title.buttonH, s), b.y + (Title.buttonH - s) / 2, s);
            Overlay.badge(gfx, b.x, b.y, b.getWidth());
            if ((mx >= b.x && my >= b.y && mx < b.x + b.getWidth() && my < b.y + Title.buttonH)) renderTooltip(Overlay.tooltip(), mx, my);
        }
        Overlay.render(gfx, width, height, true);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}

    @Inject(method = "mouseClicked", at = @At("HEAD"), cancellable = true)
    private void stclient$click(double x, double y, int button, CallbackInfoReturnable<Boolean> cir) { if (dev.stclient.social.Social.broken) return; try {
        String chat = Overlay.click(x, y);
        if (chat != null) { minecraft.setScreen(new McScreen(this, chat)); cir.setReturnValue(true); }
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
