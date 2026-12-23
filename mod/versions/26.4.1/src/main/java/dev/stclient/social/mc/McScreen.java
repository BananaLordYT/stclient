package dev.stclient.social.mc;

import com.mojang.blaze3d.platform.InputConstants;
import dev.stclient.social.ui.TextField;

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

    @Override public boolean mouseClicked(MouseButtonEvent e, boolean doubleClick) { return ui.mouseClicked(e.x(), e.y(), uiButton(e.button())) || super.mouseClicked(e, doubleClick); }
    @Override public boolean mouseScrolled(double x, double y, double h, double v) { return ui.mouseScrolled(x, y, v) || super.mouseScrolled(x, y, h, v); }
    @Override public boolean keyPressed(KeyEvent e) { return ui.keyPressed(uiKey(e.key()), uiMods(e.modifiers())) || super.keyPressed(e); }

    /** 26.3+ reports SDL key codes; the shared UI uses the GLFW codes older versions use. */
    /** 26.3+ numbers mouse buttons like SDL (left 1, middle 2, right 3); the UI uses left 0, right 1, middle 2. */
    static int uiButton(int b) {
        if (b == InputConstants.MOUSE_BUTTON_LEFT) return 0;
        if (b == InputConstants.MOUSE_BUTTON_RIGHT) return 1;
        if (b == InputConstants.MOUSE_BUTTON_MIDDLE) return 2;
        return 3 + b;
    }
    static int uiKey(int k) {
        if (k == InputConstants.KEY_RETURN) return TextField.KEY_ENTER;
        if (k == InputConstants.KEY_NUMPADENTER) return TextField.KEY_KP_ENTER;
        if (k == InputConstants.KEY_TAB) return TextField.KEY_TAB;
        if (k == InputConstants.KEY_BACKSPACE) return TextField.KEY_BACKSPACE;
        if (k == InputConstants.KEY_DELETE) return TextField.KEY_DELETE;
        if (k == InputConstants.KEY_RIGHT) return TextField.KEY_RIGHT;
        if (k == InputConstants.KEY_LEFT) return TextField.KEY_LEFT;
        if (k == InputConstants.KEY_HOME) return TextField.KEY_HOME;
        if (k == InputConstants.KEY_END) return TextField.KEY_END;
        if (k == InputConstants.KEY_A) return TextField.KEY_A;
        if (k == InputConstants.KEY_C) return TextField.KEY_C;
        if (k == InputConstants.KEY_V) return TextField.KEY_V;
        if (k == InputConstants.KEY_X) return TextField.KEY_X;
        return -1 - k; // nothing the UI handles
    }
    static int uiMods(int m) {
        return ((m & InputConstants.MOD_SHIFT) != 0 ? TextField.MOD_SHIFT : 0)
            | ((m & InputConstants.MOD_CONTROL) != 0 ? TextField.MOD_CTRL : 0)
            | ((m & InputConstants.MOD_SUPER) != 0 ? TextField.MOD_SUPER : 0);
    }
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
