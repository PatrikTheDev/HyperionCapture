# dadb (adb client) is small; keep it whole rather than risk stripping protocol code.
-keep class dadb.** { *; }
-dontwarn org.bouncycastle.**
-dontwarn org.conscrypt.**
-dontwarn org.openjsse.**
