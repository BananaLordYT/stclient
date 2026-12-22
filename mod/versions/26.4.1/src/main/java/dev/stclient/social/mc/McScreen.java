package dev.stclient.social.mc;

import dev.stclient.social.ui.Recorder;
import dev.stclient.social.ui.SelfTest;
import dev.stclient.social.ui.SocialUi;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.CharacterEvent;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;

/** Hosts the shared social UI as a Minecraft screen. */
public final class McScreen extends Screen {
    private final Screen parent;
    final SocialUi ui = new SocialUi();

    public McScreen(Screen parent, String conversation) {
        super(Component.literal("STClient Social"));
        this.parent = parent;
        if (conversation != null) ui.openChat(conversation);
    }

    /** 26.x only delivers typed characters while something holds text input focus. */
    @Override protected void init() { ui.init(width, height); minecraft.onTextInputFocusChange(this, true); }

    @Override
    public void extractRenderState(GuiGraphicsExtractor g) {
        super.extractRenderState(g);
        int mx = g.mouseX(), my = g.mouseY();
        McGfx gfx = new McGfx(g);
        if (SelfTest.active()) { Recorder r = new Recorder(gfx); ui.render(r, mx, my); SelfTest.lastFrame = r; }
        else ui.render(gfx, mx, my);
    }

    @Override public boolean mouseClicked(MouseButtonEvent e, boolean doubleClick) { return ui.mouseClicked(e.x(), e.y(), e.button()) || super.mouseClicked(e, doubleClick); }
    @Override public boolean mouseScrolled(double x, double y, double h, double v) { return ui.mouseScrolled(x, y, v) || super.mouseScrolled(x, y, h, v); }
    @Override public boolean keyPressed(KeyEvent e) { return ui.keyPressed(e.key(), e.modifiers()) || super.keyPressed(e); }
    @Override
    public boolean charTyped(CharacterEvent e) {
        boolean used = false;
        for (char c : Character.toChars(e.codepoint())) used |= ui.charTyped(c);
        return used || super.charTyped(e);
    }
    @Override public boolean isPauseScreen() { return false; }
    @Override public void onClose() { minecraft.gui.setScreen(parent); }
    @Override public void removed() { ui.removed(); minecraft.onTextInputFocusChange(this, false); }
}
