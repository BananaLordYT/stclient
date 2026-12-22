package dev.stclient.social.mc;

import com.mojang.blaze3d.platform.NativeImage;
import dev.stclient.social.ui.Gfx;
import java.util.HashMap;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.renderer.texture.ExternalTextureProvider;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.resources.Identifier;

/** Gfx for 26.4 (GuiGraphicsExtractor, texture providers). */
public final class McGfx implements Gfx {
    private static final Map<String, Identifier> images = new java.util.LinkedHashMap<>();
    private static final Map<String, int[]> sizes = new HashMap<>();
    private static int next;

    final GuiGraphicsExtractor g;
    private final Font font;

    public McGfx(GuiGraphicsExtractor g) { this.g = g; this.font = Minecraft.getInstance().font; }

    @Override public void fill(int x1, int y1, int x2, int y2, int argb) { if (x2 > x1 && y2 > y1) g.fill(x1, y1, x2, y2, argb); }
    @Override public int text(String s, int x, int y, int argb, boolean shadow) { g.text(font, s, x, y, argb, shadow); return x + font.width(s); }
    @Override public int width(String s) { return font.width(s); }
    @Override public void clip(int x1, int y1, int x2, int y2) { g.enableScissor(x1, y1, Math.max(x1, x2), Math.max(y1, y2)); }
    @Override public void unclip() { g.disableScissor(); }
    @Override public void logo(int x, int y, int size) { image("logo", dev.stclient.social.ui.Ui.logoPng(), x, y, size, size); }

    @Override
    public boolean image(String key, byte[] png, int x, int y, int w, int h) {
        Identifier id = images.get(key);
        if (id == null && !images.containsKey(key)) {
            try {
                try (NativeImage img = NativeImage.read(png)) {
                    id = Identifier.fromNamespaceAndPath("stclient_social", "dynamic/avatar_" + (next++));
                    TextureResources res = TextureResources.from2dImage(() -> "STClient avatar", img);
                    Minecraft.getInstance().getTextureManager().registerProvider(id, new ExternalTextureProvider(res));
                    sizes.put(key, new int[]{img.getWidth(), img.getHeight()});
                }
            } catch (Exception e) {
                id = null; // not a picture Minecraft can show: draw the initial instead
            }
            images.put(key, id);
            trim();
        }
        if (id == null) return false;
        int[] s = sizes.get(key);
        g.blit(GuiPipeline.TEXTURED, id, x, y, 0, 0, w, h, s[0], s[1], s[0], s[1]);
        return true;
    }

    /** Keeps at most 96 pictures in video memory. */
    private static void trim() {
        if (images.size() <= 96) return;
        String oldest = null;
        for (String k : images.keySet()) if (!k.equals("logo")) { oldest = k; break; }
        if (oldest == null) return;
        Identifier id = images.remove(oldest);
        sizes.remove(oldest);
        if (id != null) Minecraft.getInstance().getTextureManager().release(id);
    }
}
