package droid;

import android.security.keystore.*;
import java.io.*;
import java.math.BigInteger;
import java.security.*;
import java.security.cert.Certificate;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.security.spec.*;
import java.util.*;
import javax.crypto.*;
import javax.crypto.spec.SecretKeySpec;
import javax.security.auth.x500.X500Principal;

/**
 * Хранилище ключей `AndroidKeyStore`. Программное, и так себя и называет: защищённого чипа нет, аттестации нет, ключи с
 * подтверждением отпечатком не создаются. Лежит в папке клиента (`/data/misc/keystore`), файл на ключ.
 *
 * Приложение, которым начали пользоваться до появления хранилища, работает без него и дальше: своё состояние оно уже
 * разложило иначе, и найти вдруг пустое хранилище — значит потерять вход.
 */
final class Keys {
    private static final File DIR = new File("/data/misc/keystore/user_0");
    private static native byte[] secret();
    static void install(String pkg) {
        String[] old = new File("/data/user/0/" + pkg + "/shared_prefs").list();
        if (!DIR.isDirectory()) { if (old != null && old.length > 0) { android.util.Log.i("droid", "хранилище ключей: приложение создано без него"); return; } if (!DIR.mkdirs()) return; }
        Security.addProvider(new Store());
        // под этим именем приложения просят шифры для ключей хранилища: у нас их делает обычный поставщик
        java.security.Provider real = Security.getProvider("AndroidOpenSSL"); if (real != null) Security.addProvider(new Same(real));
    }
    private static final class Same extends java.security.Provider {
        Same(java.security.Provider p) { super("AndroidKeyStoreBCWorkaround", 1.0, "Android KeyStore security provider to work around Bouncy Castle"); for (Service s : p.getServices()) if (Arrays.asList("Cipher", "Mac", "Signature", "KeyAgreement").contains(s.getType())) putService(new Service(this, s.getType(), s.getAlgorithm(), s.getClassName(), null, null) { @Override public Object newInstance(Object a) throws NoSuchAlgorithmException { return s.newInstance(a); } @Override public boolean supportsParameter(Object o) { return s.supportsParameter(o); } }); }
    }
    private static final class Store extends java.security.Provider {
        Store() {
            super("AndroidKeyStore", 1.0, "Android KeyStore security provider"); add("KeyStore", "AndroidKeyStore", Spi::new); add("KeyPairGenerator", "EC", () -> new Pair("EC")); add("KeyPairGenerator", "RSA", () -> new Pair("RSA")); add("KeyGenerator", "AES", () -> new Secret("AES", 256));
            for (int n : new int[] {1, 224, 256, 384, 512}) add("KeyGenerator", "HmacSHA" + n, () -> new Secret("HmacSHA" + n, n == 1 ? 160 : n));
            for (String a : new String[] {"EC", "RSA"}) add("KeyFactory", a, Facts::new); for (String a : new String[] {"AES", "HmacSHA1", "HmacSHA224", "HmacSHA256", "HmacSHA384", "HmacSHA512"}) add("SecretKeyFactory", a, SecretFacts::new);
        }
        private void add(String type, String alg, java.util.function.Supplier<Object> make) { putService(new Service(this, type, alg, "droid.Keys", null, null) { @Override public Object newInstance(Object a) { return make.get(); } }); }
    }

    /** Запись хранилища. */
    private static final class Rec { int kind; String alg = ""; byte[] key = {}; byte[][] certs = {}; long made; int purposes, bits; String[] blocks = {}, enc = {}, sig = {}, dig = {}; long[] dates = {-1, -1, -1};
        void write(File f) throws IOException {
            File n = new File(f.getPath() + ".new"); try (FileOutputStream s = new FileOutputStream(n); DataOutputStream o = new DataOutputStream(new BufferedOutputStream(s))) {
                byte[] m = secret(); if (m != null) { o.writeInt(2); byte[] iv = new byte[12]; new SecureRandom().nextBytes(iv); o.write(iv); ByteArrayOutputStream b = new ByteArrayOutputStream(); try (DataOutputStream d = new DataOutputStream(b)) { body(d); } bytes(o, seal(1, m, iv, f, b.toByteArray())); } else body(o); o.flush(); s.getFD().sync();
            } if (!n.renameTo(f)) throw new IOException("хранилище ключей: не записано");
        }
        private void body(DataOutputStream o) throws IOException {
                o.writeInt(1); o.writeInt(kind); o.writeUTF(alg); bytes(o, key); o.writeInt(certs.length); for (byte[] c : certs) bytes(o, c); o.writeLong(made); o.writeInt(purposes); o.writeInt(bits); for (String[] a : new String[][] {blocks, enc, sig, dig}) { o.writeInt(a.length); for (String x : a) o.writeUTF(x); } for (long d : dates) o.writeLong(d);
        }
        /** Записи закрыты ключом, который хранит программа снаружи песочницы (Windows, DPAPI): копия папки клиента на другом компьютере их не откроет. */
        private static byte[] seal(int mode, byte[] m, byte[] iv, File f, byte[] x) throws IOException { try { Cipher c = Cipher.getInstance("AES/GCM/NoPadding"); c.init(mode, new SecretKeySpec(m, "AES"), new javax.crypto.spec.GCMParameterSpec(128, iv)); c.updateAAD(f.getName().getBytes("UTF-8")); return c.doFinal(x); } catch (GeneralSecurityException e) { throw new IOException(e); } }
        static Rec read(File f) { try (DataInputStream i = new DataInputStream(new BufferedInputStream(new FileInputStream(f)))) {
            int v = i.readInt(); byte[] m = secret(); if (m == null) return v == 1 ? body(i) : null; if (v != 2) return null; byte[] iv = new byte[12]; i.readFully(iv); DataInputStream d = new DataInputStream(new ByteArrayInputStream(seal(2, m, iv, f, bytes(i)))); return d.readInt() == 1 ? body(d) : null;
        } catch (IOException e) { return null; } }
        private static Rec body(DataInputStream i) throws IOException {
            Rec r = new Rec(); r.kind = i.readInt(); r.alg = i.readUTF(); r.key = bytes(i); r.certs = new byte[count(i)][]; for (int n = 0; n < r.certs.length; n++) r.certs[n] = bytes(i); r.made = i.readLong(); r.purposes = i.readInt(); r.bits = i.readInt(); String[][] a = new String[4][]; for (int n = 0; n < 4; n++) { a[n] = new String[count(i)]; for (int k = 0; k < a[n].length; k++) a[n][k] = i.readUTF(); } r.blocks = a[0]; r.enc = a[1]; r.sig = a[2]; r.dig = a[3]; for (int n = 0; n < 3; n++) r.dates[n] = i.readLong(); return r;
        }
        private static void bytes(DataOutputStream o, byte[] b) throws IOException { o.writeInt(b.length); o.write(b); }
        private static byte[] bytes(DataInputStream i) throws IOException { int n = i.readInt(); if (n < 0 || n > 1 << 20) throw new IOException(); byte[] b = new byte[n]; i.readFully(b); return b; }
        private static int count(DataInputStream i) throws IOException { int n = i.readInt(); if (n < 0 || n > 64) throw new IOException(); return n; }
        Key open() throws GeneralSecurityException { return kind == 1 ? new SecretKeySpec(key, alg) : kind == 2 ? KeyFactory.getInstance(alg, "AndroidOpenSSL").generatePrivate(new PKCS8EncodedKeySpec(key)) : null; }
        static Date day(long d) { return d < 0 ? null : new Date(d); } static long day(Date d) { return d == null ? -1 : d.getTime(); }
        KeyInfo info(String alias) { return new KeyInfo(alias, false, KeyProperties.ORIGIN_UNKNOWN, bits, day(dates[0]), day(dates[1]), day(dates[2]), purposes, enc, sig, dig, blocks, false, 0, 0, false, false, false, false, false); }
        void from(KeyGenParameterSpec s) { purposes = s.getPurposes(); blocks = some(s.getBlockModes()); enc = some(s.getEncryptionPaddings()); sig = some(s.getSignaturePaddings()); dig = s.isDigestsSpecified() ? some(s.getDigests()) : dig; dates = new long[] {day(s.getKeyValidityStart()), day(s.getKeyValidityForOriginationEnd()), day(s.getKeyValidityForConsumptionEnd())}; }
        private static String[] some(String[] a) { return a == null ? new String[0] : a; }
    }
    private static File file(String alias) { StringBuilder b = new StringBuilder(); try { for (byte x : MessageDigest.getInstance("SHA-256").digest(alias.getBytes("UTF-8"))) b.append(String.format("%02x", x)); } catch (GeneralSecurityException | UnsupportedEncodingException e) { throw new ProviderException(e); } return new File(DIR, b.toString()); }
    /** Имена ключей: файл назван хешем, само имя — рядом. */
    private static synchronized void put(String alias, Rec r) { try { File f = file(alias); r.made = System.currentTimeMillis(); r.write(f); try (FileOutputStream o = new FileOutputStream(f.getPath() + ".name")) { o.write(alias.getBytes("UTF-8")); } } catch (IOException e) { throw new ProviderException(e); } }
    private static synchronized Rec get(String alias) { return alias == null ? null : Rec.read(file(alias)); }
    private static synchronized Set<String> names() { Set<String> s = new TreeSet<>(); File[] a = DIR.listFiles((d, n) -> n.endsWith(".name")); if (a != null) for (File f : a) try { String n = new String(java.nio.file.Files.readAllBytes(f.toPath()), "UTF-8"); if (file(n).exists()) s.add(n); } catch (IOException e) { /* пропал между списком и чтением */ } return s; }

    /** Сам ключ: наружу виден как обычный, но помнит своё имя — по нему отвечает `KeyInfo`. */
    private static final Map<String, String> SEEN = Collections.synchronizedMap(new HashMap<>());
    private static String print(byte[] k) { try { return android.util.Base64.encodeToString(MessageDigest.getInstance("SHA-256").digest(k), 0); } catch (NoSuchAlgorithmException e) { throw new ProviderException(e); } }
    private static Key seen(String alias, Key k) { if (k != null && k.getEncoded() != null) SEEN.put(print(k.getEncoded()), alias); return k; }
    private static KeyInfo info(Key k) throws InvalidKeySpecException { String a = k == null || k.getEncoded() == null ? null : SEEN.get(print(k.getEncoded())); Rec r = get(a); if (r == null) throw new InvalidKeySpecException("Unsupported key type: " + (k == null ? null : k.getClass().getName())); return r.info(a); }

    private static KeyGenParameterSpec check(AlgorithmParameterSpec p) throws InvalidAlgorithmParameterException {
        if (p instanceof android.security.KeyPairGeneratorSpec) { android.security.KeyPairGeneratorSpec o = (android.security.KeyPairGeneratorSpec) p; KeyGenParameterSpec.Builder b = new KeyGenParameterSpec.Builder(o.getKeystoreAlias(), 15).setCertificateSubject(o.getSubjectDN()).setCertificateSerialNumber(o.getSerialNumber()).setCertificateNotBefore(o.getStartDate()).setCertificateNotAfter(o.getEndDate()).setDigests("NONE", "SHA-1", "SHA-256", "SHA-384", "SHA-512").setBlockModes("ECB").setEncryptionPaddings("NoPadding", "PKCS1Padding", "OAEPPadding").setSignaturePaddings("PKCS1", "PSS").setRandomizedEncryptionRequired(false); if (o.getKeySize() > 0) b.setKeySize(o.getKeySize()); if (o.getAlgorithmParameterSpec() != null) b.setAlgorithmParameterSpec(o.getAlgorithmParameterSpec()); return b.build(); }
        if (!(p instanceof KeyGenParameterSpec)) throw new InvalidAlgorithmParameterException("Unsupported params class: " + (p == null ? null : p.getClass().getName()) + ". Supported: " + KeyGenParameterSpec.class.getName());
        KeyGenParameterSpec s = (KeyGenParameterSpec) p; if (s.isUserAuthenticationRequired()) throw new InvalidAlgorithmParameterException(new IllegalStateException("Secure lock screen must be enabled to create keys requiring user authentication")); return s;
    }
    private static void able(KeyGenParameterSpec s) { if (s == null) throw new IllegalStateException("Not initialized"); if (s.isStrongBoxBacked()) throw new StrongBoxUnavailableException("Failed to generate key"); if (s.getAttestationChallenge() != null) throw new ProviderException("Failed to generate attestation certificate chain"); }

    private static final class Pair extends KeyPairGeneratorSpi {
        private final String alg; private KeyGenParameterSpec s;
        Pair(String a) { alg = a; }
        @Override public void initialize(int n, SecureRandom r) { throw new IllegalArgumentException(KeyGenParameterSpec.class.getName() + " required to initialize this KeyPairGenerator"); }
        @Override public void initialize(AlgorithmParameterSpec p, SecureRandom r) throws InvalidAlgorithmParameterException { s = check(p); }
        @Override public KeyPair generateKeyPair() {
            able(s); try {
                KeyPairGenerator g = KeyPairGenerator.getInstance(alg, "AndroidOpenSSL"); AlgorithmParameterSpec a = s.getAlgorithmParameterSpec(); int bits = s.getKeySize() > 0 ? s.getKeySize() : alg.equals("EC") ? 256 : 2048; if (a != null) g.initialize(a); else g.initialize(bits); KeyPair k = g.generateKeyPair();
                if (k.getPublic() instanceof java.security.interfaces.ECPublicKey) bits = ((java.security.interfaces.ECPublicKey) k.getPublic()).getParams().getCurve().getField().getFieldSize(); else if (k.getPublic() instanceof java.security.interfaces.RSAPublicKey) bits = ((java.security.interfaces.RSAPublicKey) k.getPublic()).getModulus().bitLength();
                com.android.org.bouncycastle.x509.X509V3CertificateGenerator c = new com.android.org.bouncycastle.x509.X509V3CertificateGenerator(); c.setPublicKey(k.getPublic()); c.setSerialNumber(s.getCertificateSerialNumber()); c.setSubjectDN(s.getCertificateSubject()); c.setIssuerDN(s.getCertificateSubject()); c.setNotBefore(s.getCertificateNotBefore()); c.setNotAfter(s.getCertificateNotAfter()); c.setSignatureAlgorithm(alg.equals("EC") ? "SHA256WithECDSA" : "SHA256WithRSA");
                Rec r = new Rec(); r.from(s); r.kind = 2; r.alg = alg; r.bits = bits; r.key = k.getPrivate().getEncoded(); r.certs = new byte[][] {c.generate(k.getPrivate()).getEncoded()}; put(s.getKeystoreAlias(), r); seen(s.getKeystoreAlias(), k.getPrivate()); return k;
            } catch (GeneralSecurityException e) { throw new ProviderException("Failed to generate key pair", e); }
        }
    }
    private static final class Secret extends KeyGeneratorSpi {
        private final String alg; private final int size; private KeyGenParameterSpec s;
        Secret(String a, int n) { alg = a; size = n; }
        @Override protected void engineInit(SecureRandom r) { throw new UnsupportedOperationException("Cannot initialize without a " + KeyGenParameterSpec.class.getName() + " parameter"); }
        @Override protected void engineInit(int n, SecureRandom r) { engineInit(r); }
        @Override protected void engineInit(AlgorithmParameterSpec p, SecureRandom r) throws InvalidAlgorithmParameterException { KeyGenParameterSpec x = check(p); int n = x.getKeySize(); if (n > 0 && (n % 8 != 0 || alg.equals("AES") && n != 128 && n != 192 && n != 256)) throw new InvalidAlgorithmParameterException("Unsupported key size: " + n); s = x; }
        @Override protected SecretKey engineGenerateKey() { able(s); Rec r = new Rec(); r.from(s); r.kind = 1; r.alg = alg; r.bits = s.getKeySize() > 0 ? s.getKeySize() : size; r.key = new byte[r.bits / 8]; new SecureRandom().nextBytes(r.key); put(s.getKeystoreAlias(), r); return (SecretKey) seen(s.getKeystoreAlias(), new SecretKeySpec(r.key, alg)); }
    }
    private static final class Facts extends KeyFactorySpi {
        @Override protected <T extends KeySpec> T engineGetKeySpec(Key k, Class<T> c) throws InvalidKeySpecException { if (c == KeyInfo.class) return c.cast(info(k)); try { return KeyFactory.getInstance(k.getAlgorithm(), "AndroidOpenSSL").getKeySpec(k, c); } catch (GeneralSecurityException e) { throw new InvalidKeySpecException(e); } }
        @Override protected PrivateKey engineGeneratePrivate(KeySpec s) throws InvalidKeySpecException { throw new InvalidKeySpecException("To generate a key pair in Android Keystore, use KeyPairGenerator initialized with " + KeyGenParameterSpec.class.getName()); }
        @Override protected PublicKey engineGeneratePublic(KeySpec s) throws InvalidKeySpecException { throw new InvalidKeySpecException("To generate a key pair in Android Keystore, use KeyPairGenerator initialized with " + KeyGenParameterSpec.class.getName()); }
        @Override protected Key engineTranslateKey(Key k) { return k; }
    }
    private static final class SecretFacts extends SecretKeyFactorySpi {
        @Override protected KeySpec engineGetKeySpec(SecretKey k, Class<?> c) throws InvalidKeySpecException { if (c != KeyInfo.class) throw new InvalidKeySpecException("Unsupported key spec: " + c); return info(k); }
        @Override protected SecretKey engineGenerateSecret(KeySpec s) throws InvalidKeySpecException { throw new InvalidKeySpecException("To generate secret key in Android Keystore, use KeyGenerator initialized with " + KeyGenParameterSpec.class.getName()); }
        @Override protected SecretKey engineTranslateKey(SecretKey k) { return k; }
    }
    private static final class Spi extends KeyStoreSpi {
        @Override public Key engineGetKey(String a, char[] p) throws UnrecoverableKeyException { Rec r = get(a); if (r == null) return null; try { return seen(a, r.open()); } catch (GeneralSecurityException e) { UnrecoverableKeyException x = new UnrecoverableKeyException("Failed to obtain information about key"); x.initCause(e); throw x; } }
        @Override public Certificate[] engineGetCertificateChain(String a) { Rec r = get(a); if (r == null || r.certs.length == 0) return null; try { CertificateFactory f = CertificateFactory.getInstance("X.509"); Certificate[] c = new Certificate[r.certs.length]; for (int i = 0; i < c.length; i++) c[i] = f.generateCertificate(new ByteArrayInputStream(r.certs[i])); return c; } catch (GeneralSecurityException e) { return null; } }
        @Override public Certificate engineGetCertificate(String a) { Certificate[] c = engineGetCertificateChain(a); return c == null ? null : c[0]; }
        @Override public Date engineGetCreationDate(String a) { Rec r = get(a); return r == null ? null : new Date(r.made); }
        @Override public void engineSetKeyEntry(String a, Key k, char[] p, Certificate[] c) throws KeyStoreException { if (p != null && p.length > 0) throw new KeyStoreException("entries cannot be protected with passwords"); save(a, k, c, null); }
        @Override public void engineSetKeyEntry(String a, byte[] k, Certificate[] c) throws KeyStoreException { throw new KeyStoreException("Operation not supported because key encoding is unknown"); }
        @Override public void engineSetCertificateEntry(String a, Certificate c) throws KeyStoreException { Rec o = get(a); if (o != null && o.kind != 3) throw new KeyStoreException("Entry exists and is not a trusted certificate"); try { Rec r = new Rec(); r.kind = 3; r.certs = new byte[][] {c.getEncoded()}; put(a, r); } catch (GeneralSecurityException e) { throw new KeyStoreException(e); } }
        @Override public void engineDeleteEntry(String a) { synchronized (Keys.class) { File f = file(a); new File(f.getPath() + ".name").delete(); f.delete(); } }
        @Override public Enumeration<String> engineAliases() { return Collections.enumeration(names()); }
        @Override public boolean engineContainsAlias(String a) { if (a == null) throw new NullPointerException("alias == null"); return get(a) != null; }
        @Override public int engineSize() { return names().size(); }
        @Override public boolean engineIsKeyEntry(String a) { Rec r = get(a); return r != null && r.kind != 3; }
        @Override public boolean engineIsCertificateEntry(String a) { Rec r = get(a); return r != null && r.kind == 3; }
        @Override public String engineGetCertificateAlias(Certificate c) { if (c != null) for (String a : names()) if (c.equals(engineGetCertificate(a))) return a; return null; }
        @Override public void engineStore(OutputStream o, char[] p) { throw new UnsupportedOperationException("Can not serialize AndroidKeyStore to OutputStream"); }
        @Override public void engineLoad(InputStream i, char[] p) throws IOException { if (i != null) throw new IllegalArgumentException("InputStream not supported"); if (p != null) throw new IllegalArgumentException("password not supported"); }
        @Override public void engineSetEntry(String a, KeyStore.Entry e, KeyStore.ProtectionParameter p) throws KeyStoreException {
            KeyProtection q = p instanceof KeyProtection ? (KeyProtection) p : null; if (q != null && q.isUserAuthenticationRequired()) throw new KeyStoreException(new IllegalStateException("Secure lock screen must be enabled to create keys requiring user authentication")); if (q != null && q.isStrongBoxBacked()) throw new KeyStoreException(new StrongBoxUnavailableException("Failed to import key"));
            if (e instanceof KeyStore.SecretKeyEntry) save(a, ((KeyStore.SecretKeyEntry) e).getSecretKey(), null, q); else if (e instanceof KeyStore.PrivateKeyEntry) save(a, ((KeyStore.PrivateKeyEntry) e).getPrivateKey(), ((KeyStore.PrivateKeyEntry) e).getCertificateChain(), q); else if (e instanceof KeyStore.TrustedCertificateEntry) engineSetCertificateEntry(a, ((KeyStore.TrustedCertificateEntry) e).getTrustedCertificate()); else throw new KeyStoreException("Entry must be a PrivateKeyEntry, SecretKeyEntry or TrustedCertificateEntry; was " + e);
        }
        private static void save(String a, Key k, Certificate[] c, KeyProtection q) throws KeyStoreException {
            try { Rec r = new Rec(); r.alg = k.getAlgorithm(); r.key = k.getEncoded(); if (r.key == null) throw new KeyStoreException("Key must have its key material available"); if (k instanceof SecretKey) { r.kind = 1; r.bits = r.key.length * 8; } else if (k instanceof PrivateKey) { r.kind = 2; if (c == null || c.length == 0) throw new KeyStoreException("Must supply at least one Certificate with PrivateKey"); r.certs = new byte[c.length][]; for (int i = 0; i < c.length; i++) r.certs[i] = c[i].getEncoded(); PublicKey u = c[0].getPublicKey(); r.bits = u instanceof java.security.interfaces.RSAPublicKey ? ((java.security.interfaces.RSAPublicKey) u).getModulus().bitLength() : u instanceof java.security.interfaces.ECPublicKey ? ((java.security.interfaces.ECPublicKey) u).getParams().getCurve().getField().getFieldSize() : 0; } else throw new KeyStoreException("Unsupported key: " + k);
                if (q != null) { r.purposes = q.getPurposes(); r.blocks = Rec.some(q.getBlockModes()); r.enc = Rec.some(q.getEncryptionPaddings()); r.sig = Rec.some(q.getSignaturePaddings()); if (q.isDigestsSpecified()) r.dig = Rec.some(q.getDigests()); } put(a, r);
            } catch (GeneralSecurityException e) { throw e instanceof KeyStoreException ? (KeyStoreException) e : new KeyStoreException(e); }
        }
    }
}
