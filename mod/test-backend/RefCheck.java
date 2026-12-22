import org.objectweb.asm.*;
import java.util.*;
import java.util.zip.*;

/**
 * RefCheck <mod.jar> <mc.jar[:lib.jar...]>
 * Checks that every net.minecraft / com.mojang class, method and field the mod jar uses exists in the
 * given Minecraft jars with the same descriptor, and that every @Mixin target and @Inject method exists.
 */
public class RefCheck {
    static class C { String sup; String[] itf = new String[0]; Set<String> m = new HashSet<>(), mNames = new HashSet<>(), f = new HashSet<>(); }
    static Map<String, C> mc = new HashMap<>();
    static boolean ours(String o) { return o.startsWith("net/minecraft/") || o.startsWith("com/mojang/"); }
    static boolean has(String owner, String key, int kind, Set<String> seen) { // kind 0 method, 1 field, 2 method name only
        C c = mc.get(owner);
        if (c == null) return !ours(owner);
        if (!seen.add(owner)) return false;
        if ((kind == 0 ? c.m : kind == 1 ? c.f : c.mNames).contains(key)) return true;
        if (c.sup != null && has(c.sup, key, kind, seen)) return true;
        for (String i : c.itf) if (has(i, key, kind, seen)) return true;
        return false;
    }
    static void types(String desc, Set<String> out) {
        for (Type t : desc.startsWith("(") ? concat(Type.getArgumentTypes(desc), Type.getReturnType(desc)) : new Type[]{Type.getType(desc)}) {
            Type e = t.getSort() == Type.ARRAY ? t.getElementType() : t;
            if (e.getSort() == Type.OBJECT) out.add(e.getInternalName());
        }
    }
    static Type[] concat(Type[] a, Type b) { Type[] r = Arrays.copyOf(a, a.length + 1); r[a.length] = b; return r; }
    public static void main(String[] a) throws Exception {
        for (String jar : a[1].split(":")) try (ZipFile z = new ZipFile(jar)) {
            for (Enumeration<? extends ZipEntry> e = z.entries(); e.hasMoreElements();) {
                ZipEntry en = e.nextElement(); if (!en.getName().endsWith(".class")) continue;
                ClassReader r = new ClassReader(z.getInputStream(en)); C c = new C();
                c.sup = r.getSuperName(); c.itf = r.getInterfaces();
                r.accept(new ClassVisitor(Opcodes.ASM9) {
                    public MethodVisitor visitMethod(int acc, String n, String d, String s, String[] ex) { c.m.add(n + d); c.mNames.add(n); return null; }
                    public FieldVisitor visitField(int acc, String n, String d, String s, Object v) { c.f.add(n + ":" + d); return null; }
                }, ClassReader.SKIP_CODE);
                mc.putIfAbsent(r.getClassName(), c);
            }
        }
        Set<String> missing = new TreeSet<>();
        int[] counted = {0};
        try (ZipFile z = new ZipFile(a[0])) {
            for (Enumeration<? extends ZipEntry> e = z.entries(); e.hasMoreElements();) {
                ZipEntry en = e.nextElement(); if (!en.getName().endsWith(".class")) continue;
                ClassReader r = new ClassReader(z.getInputStream(en)); String me = r.getClassName();
                List<String> targets = new ArrayList<>();
                List<String> injects = new ArrayList<>();
                Set<String> used = new HashSet<>();
                if (r.getSuperName() != null) used.add(r.getSuperName());
                used.addAll(Arrays.asList(r.getInterfaces()));
                r.accept(new ClassVisitor(Opcodes.ASM9) {
                    public AnnotationVisitor visitAnnotation(String d, boolean vis) {
                        if (!d.equals("Lorg/spongepowered/asm/mixin/Mixin;")) return null;
                        return new AnnotationVisitor(Opcodes.ASM9) {
                            public AnnotationVisitor visitArray(String n) {
                                return new AnnotationVisitor(Opcodes.ASM9) {
                                    public void visit(String n2, Object v) { if (v instanceof Type) targets.add(((Type) v).getInternalName()); else if (v instanceof String) targets.add(((String) v).replace('.', '/')); }
                                };
                            }
                        };
                    }
                    public FieldVisitor visitField(int acc, String n, String d, String s, Object v) { types(d, used); return null; }
                    public MethodVisitor visitMethod(int acc, String n, String d, String s, String[] ex) {
                        types(d, used);
                        return new MethodVisitor(Opcodes.ASM9) {
                            public AnnotationVisitor visitAnnotation(String ad, boolean vis) {
                                if (!ad.startsWith("Lorg/spongepowered/asm/mixin/injection/")) return null;
                                return new AnnotationVisitor(Opcodes.ASM9) {
                                    public AnnotationVisitor visitArray(String n) {
                                        if (!n.equals("method")) return null;
                                        return new AnnotationVisitor(Opcodes.ASM9) { public void visit(String n2, Object v) { injects.add((String) v); } };
                                    }
                                };
                            }
                            public void visitMethodInsn(int op, String o, String mn, String md, boolean itf) {
                                counted[0]++;
                                if (o.startsWith("[")) return;
                                types(md, used); used.add(o);
                                if (ours(o) && !has(o, mn + md, 0, new HashSet<>())) missing.add(me + " -> " + o + "." + mn + md);
                            }
                            public void visitFieldInsn(int op, String o, String fn, String fd) {
                                counted[0]++; types(fd, used); used.add(o);
                                if (ours(o) && !has(o, fn + ":" + fd, 1, new HashSet<>())) missing.add(me + " -> " + o + "." + fn + ":" + fd);
                            }
                            public void visitTypeInsn(int op, String t) { if (!t.startsWith("[")) used.add(t); else types(t, used); }
                            public void visitLdcInsn(Object v) { if (v instanceof Type) types(((Type) v).getDescriptor(), used); }
                        };
                    }
                }, 0);
                for (String t : used) if (ours(t) && !mc.containsKey(t)) missing.add(me + " -> class " + t);
                for (String t : targets) {
                    if (!mc.containsKey(t)) { missing.add(me + " -> mixin target " + t); continue; }
                    for (String inj : injects) {
                        String name = inj.contains("(") ? inj.substring(0, inj.indexOf('(')) : inj;
                        String desc = inj.contains("(") ? inj.substring(inj.indexOf('(')) : null;
                        boolean ok = desc == null ? mc.get(t).mNames.contains(name) : mc.get(t).m.contains(name + desc);
                        if (!ok) missing.add(me + " -> injects into " + t + "." + inj + " (not declared there)");
                    }
                }
            }
        }
        for (String s : missing) System.out.println("MISSING " + s);
        if (counted[0] == 0) { System.out.println("no code found in " + a[0]); System.exit(2); }
        System.out.println(missing.isEmpty() ? "OK" : missing.size() + " missing");
        System.exit(missing.isEmpty() ? 0 : 1);
    }
}
