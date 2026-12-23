# The default rules already keep the manifest's classes and anything with native methods,
# which is all that is reached from outside.
-repackageclasses ''
-allowaccessmodification
-assumenosideeffects class android.util.Log {
    public static int v(...);
    public static int d(...);
}
