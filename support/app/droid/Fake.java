package droid;

import android.os.Binder;
import android.os.IBinder;
import android.os.IInterface;
import android.util.Log;
import java.lang.reflect.*;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Служба системы внутри процесса приложения. Интерфейс AIDL целиком, а отвечает объект, у которого есть методы с теми же
 * именами и параметрами; чего нет — пустой ответ и строка в журнале.
 */
final class Fake implements InvocationHandler {
    private static final Object NONE = new Object();
    private static final Set<String> SAID = Collections.synchronizedSet(new HashSet<String>());
    private final Class<?> face;
    private final Object impl;
    private final Map<Method, Object> found = new ConcurrentHashMap<>();
    final Binder binder;

    private Fake(Class<?> face, Object impl) { this.face = face; this.impl = impl; binder = new Binder(); }

    @SuppressWarnings("unchecked")
    static <T extends IInterface> T of(Class<T> face, Object impl) {
        Fake f = new Fake(face, impl);
        T p = (T) Proxy.newProxyInstance(face.getClassLoader(), new Class<?>[] {face}, f);
        String d = face.getName();
        try { Field x = Class.forName(d + "$Stub", false, face.getClassLoader()).getDeclaredField("DESCRIPTOR"); x.setAccessible(true); d = (String) x.get(null); } catch (ReflectiveOperationException e) { /* имя интерфейса и есть описатель */ }
        f.binder.attachInterface(p, d);
        return p;
    }
    /** Обычный интерфейс, не служба: отвечает `impl`, остальное пусто. */
    static <T> T face(Class<T> face, Object impl) { return face.cast(Proxy.newProxyInstance(face.getClassLoader(), new Class<?>[] {face}, new Fake(face, impl))); }
    static IBinder binder(String face, Object impl) {
        try { return of(Class.forName(face).asSubclass(IInterface.class), impl).asBinder(); } catch (ClassNotFoundException e) { Log.w("droid", "нет интерфейса " + face); return null; }
    }

    @Override public Object invoke(Object self, Method m, Object[] a) throws Throwable {
        if (m.getDeclaringClass() == Object.class) {
            switch (m.getName()) { case "equals": return self == a[0]; case "hashCode": return System.identityHashCode(self); default: return face.getSimpleName(); }
        }
        if (m.getName().equals("asBinder") && (a == null || a.length == 0)) return binder;
        Object t = found.get(m);
        if (t == null) { t = NONE; if (impl != null) try { Method x = impl.getClass().getMethod(m.getName(), m.getParameterTypes()); x.setAccessible(true); t = x; } catch (NoSuchMethodException e) { /* пустой ответ */ } found.put(m, t); }
        if (t != NONE) try { return ((Method) t).invoke(impl, a); } catch (InvocationTargetException e) { throw e.getCause(); }
        String n = face.getSimpleName() + "." + m.getName();
        if (SAID.add(n)) Log.v("droid", "пустой ответ: " + n);
        return empty(m.getReturnType());
    }
    static Object empty(Class<?> r) {
        if (r == boolean.class) return false;
        if (r == int.class) return 0;
        if (r == long.class) return 0L;
        if (r == float.class) return 0f;
        if (r == double.class) return 0.0;
        if (r == byte.class) return (byte) 0;
        if (r == char.class) return (char) 0;
        if (r == List.class) return new ArrayList<>();
        if (r == Map.class) return new HashMap<>();
        if (r == android.content.pm.ParceledListSlice.class) return android.content.pm.ParceledListSlice.emptyList();
        if (r.isArray()) return Array.newInstance(r.getComponentType(), 0);
        return null;
    }
}
