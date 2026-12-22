package dev.stclient.social.mc;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.blaze3d.vertex.PoseStack;
import dev.stclient.social.ui.Gfx;
import dev.stclient.social.ui.Ui;
import java.util.ArrayDeque;
import java.util.Deque;
import java.util.HashMap;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiComponent;
import net.minecraft.client.renderer.texture.DynamicTexture;
import net.minecraft.resources.ResourceLocation;

/** Gfx for 1.16 - 1.16.5 (PoseStack + GuiComponent). */
public final class McGfx implements Gfx {
    private static final Map<String, ResourceLocation> images = new java.util.LinkedHashMap<>();
    private static final Map<String, int[]> sizes = new HashMap<>();
    private static final Deque<int[]> clips = new ArrayDeque<>();
    private static int next;

    final PoseStack pose;
    private final Font font;

    public McGfx(PoseStack pose) { this.pose = pose; this.font = Minecraft.getInstance().font; }

    @Override public void fill(int x1, int y1, int x2, int y2, int argb) { if (x2 > x1 && y2 > y1) GuiComponent.fill(pose, x1, y1, x2, y2, argb); }
    @Override
    public int text(String s, int x, int y, int argb, boolean shadow) {
        if (shadow) font.drawShadow(pose, s, x, y, argb); else font.draw(pose, s, x, y, argb);
        return x + font.width(s);
    }
    @Override public int width(String s) { return font.width(s); }
    @Override
    public void clip(int x1, int y1, int x2, int y2) {
        int[] c = {x1, y1, Math.max(x1, x2), Math.max(y1, y2)};
        int[] top = clips.peek();
        if (top != null) c = new int[]{Math.max(c[0], top[0]), Math.max(c[1], top[1]), Math.min(c[2], top[2]), Math.min(c[3], top[3])};
        c[2] = Math.max(c[0], c[2]); c[3] = Math.max(c[1], c[3]);
        clips.push(c);
        scissor(c);
    }
    @Override
    public void unclip() {
        clips.poll();
        int[] top = clips.peek();
        if (top == null) RenderSystem.disableScissor(); else scissor(top);
    }
    /** GUI rectangle to window pixels (y counted from the bottom). */
    private static void scissor(int[] c) {
        com.mojang.blaze3d.platform.Window w = Minecraft.getInstance().getWindow();
        double k = w.getGuiScale();
        int x = (int) Math.round(c[0] * k), y = (int) Math.round(w.getHeight() - c[3] * k);
        RenderSystem.enableScissor(x, Math.max(0, y), Math.max(0, (int) Math.round((c[2] - c[0]) * k)), Math.max(0, (int) Math.round((c[3] - c[1]) * k)));
    }
    @Override public void logo(int x, int y, int size) { image("logo", Ui.logoPng(), x, y, size, size); }

    @Override
    public boolean image(String key, byte[] png, int x, int y, int w, int h) {
        ResourceLocation id = images.get(key);
        if (id == null && !images.containsKey(key)) {
            try {
                NativeImage img = NativeImage.read(new java.io.ByteArrayInputStream(png));
                id = new ResourceLocation("stclient_social", "dynamic/avatar_" + (next++));
                Minecraft.getInstance().getTextureManager().register(id, new DynamicTexture(img));
                sizes.put(key, new int[]{img.getWidth(), img.getHeight()});
            } catch (Exception e) {
                id = null; // not a picture Minecraft can show: draw the initial instead
            }
            images.put(key, id);
            trim();
        }
        if (id == null) return false;
        int[] s = sizes.get(key);
        Minecraft.getInstance().getTextureManager().bind(id);
        RenderSystem.color4f(1, 1, 1, 1);
        RenderSystem.enableBlend();
        GuiComponent.blit(pose, x, y, w, h, 0, 0, s[0], s[1], s[0], s[1]);
        RenderSystem.disableBlend();
        return true;
    }

    /** Keeps at most 96 pictures in video memory. */
    private static void trim() {
        if (images.size() <= 96) return;
        String oldest = null;
        for (String k : images.keySet()) if (!k.equals("logo")) { oldest = k; break; }
        if (oldest == null) return;
        ResourceLocation id = images.remove(oldest);
        sizes.remove(oldest);
        if (id != null) Minecraft.getInstance().getTextureManager().release(id);
    }
}
