package dev.stclient.social.mc;

import com.mojang.blaze3d.platform.NativeImage;
import dev.stclient.social.Social;
import dev.stclient.social.ui.Platform;
import dev.stclient.social.ui.SelfTest;
import dev.stclient.social.ui.SocialUi;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.Util;

final class McPlatform implements Platform, SelfTest.Hooks {
    private static Minecraft mc() { return Minecraft.getInstance(); }

    @Override public String clipboard() { return mc().keyboardHandler.getClipboard(); }
    @Override public void setClipboard(String s) { mc().keyboardHandler.setClipboard(s); }
    @Override public void openUrl(String url) { if (url.startsWith("https://")) Util.getPlatform().openUri(url); }
    @Override
    public void sound(String kind) {
        if ("notify".equals(kind)) mc().getSoundManager().play(SimpleSoundInstance.forUI(SoundEvents.NOTE_BLOCK_BELL, 1.6f, 0.45f));
        else mc().getSoundManager().play(SimpleSoundInstance.forUI(SoundEvents.UI_BUTTON_CLICK, 1.0f));
    }
    @Override public void close() { if (mc().screen instanceof McScreen) mc().screen.onClose(); }
    @Override public boolean inGame() { return mc().level != null; }

    // ---------------------------------------------------------------- self-test
    @Override
    public void screenshot(Path file) {
        NativeImage img = Screenshot.takeScreenshot(mc().getWindow().getWidth(), mc().getWindow().getHeight(), mc().getMainRenderTarget());
        try { Files.createDirectories(file.getParent()); img.writeToFile(file); } catch (Exception e) { Social.log("screenshot failed: " + e); }
        finally { img.close(); }
    }
    @Override public void setGuiScale(int scale) { mc().options.guiScale = scale; mc().resizeDisplay(); }
    @Override public int maxGuiScale() { return mc().getWindow().calculateScale(0, mc().isEnforceUnicode()); }
    @Override public void openTitle() { mc().setScreen(new TitleScreen()); }
    @Override public void openSocial() { mc().setScreen(new McScreen(new TitleScreen(), null)); }
    @Override public SocialUi socialUi() { return mc().screen instanceof McScreen ? ((McScreen) mc().screen).ui : null; }
    @Override
    public List<int[]> titleWidgets() {
        List<int[]> out = new ArrayList<>();
        if (!(mc().screen instanceof TitleScreen)) return out;
        for (GuiEventListener l : mc().screen.children()) {
            if (!(l instanceof AbstractWidget)) continue;
            AbstractWidget w = (AbstractWidget) l;
            if (!w.visible) continue;
            int kind = w == Title.button ? 1 : Title.isRealms(w) ? 2 : 0;
            out.add(new int[]{w.x, w.y, w.getWidth(), w == Title.button ? Title.buttonH : 20, kind});
        }
        return out;
    }
    @Override public int[] screenSize() { return new int[]{mc().getWindow().getGuiScaledWidth(), mc().getWindow().getGuiScaledHeight()}; }
    @Override public boolean loading() { return mc().getOverlay() != null; }
    @Override public void quit() { mc().stop(); }
}
