# Keep stack traces readable and component names stable across local upgrades.
-dontobfuscate

# The VM resolves these methods by their JNI names. The Rust transfer pump
# also calls the private exchange method through GetMethodID on the same thread.
-keepclasseswithmembers,includedescriptorclasses class dev.mori.** {
    native <methods>;
}
-keepclassmembers class dev.mori.MoriStream {
    private long exchange(int,long);
}
