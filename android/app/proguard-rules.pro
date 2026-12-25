# The default rules already keep the manifest's classes and anything with native methods.
# These are what the native side calls by name.
-keepclassmembers class io.github.codepls302.pawse.Native {
    static void event(java.lang.String);
}
-keep class org.rustls.platformverifier.** { *; }
-repackageclasses ''
-allowaccessmodification
-assumenosideeffects class android.util.Log {
    public static int v(...);
    public static int d(...);
}
