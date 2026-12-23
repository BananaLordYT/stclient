package dev.stclient.social.mc.mixin;

import dev.stclient.social.mc.McGfx;
import dev.stclient.social.mc.McScreen;
import dev.stclient.social.ui.Overlay;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.screens.PauseScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.contents.TranslatableContents;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** A small STClient button left of "Back to Game", so friends and chats are one click away in-game. */
@Mixin(PauseScreen.class)
public abstract class PauseScreenMixin extends Screen {
    @Unique private Button stclient$button;

    protected PauseScreenMixin(Component title) { super(title); }

    @Inject(method = "init", at = @At("TAIL"))
    private void stclient$init(CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        stclient$button = null;
        AbstractWidget back = null;
        for (GuiEventListener l : children()) {
            if (l instanceof AbstractWidget && ((AbstractWidget) l).getMessage().getContents() instanceof TranslatableContents
                    && "menu.returnToGame".equals(((TranslatableContents) ((AbstractWidget) l).getMessage().getContents()).getKey())) back = (AbstractWidget) l;
        }
        if (back == null || back.getX() < 24) return;
        Screen self = this;
        stclient$button = Button.builder(Component.empty(), b -> minecraft.gui.setScreen(new McScreen(self, null)))
                .bounds(back.getX() - 24, back.getY(), 20, 20).build();
        addRenderableWidget(stclient$button);
        dev.stclient.social.mc.Title.pauseButton = stclient$button;
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}

    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void stclient$render(GuiGraphicsExtractor g, int mx, int my, float delta, CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        Button b = stclient$button;
        if (b == null) return;
        McGfx gfx = new McGfx(g);
        gfx.logo(b.getX() + 2, b.getY() + 2, 16);
        Overlay.badge(gfx, b.getX(), b.getY(), b.getWidth());
        if (b.isHovered()) g.setTooltipForNextFrame(font, Component.literal(Overlay.tooltip()), mx, my);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
