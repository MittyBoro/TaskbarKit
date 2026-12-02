namespace TaskbarKit.Editor;

internal static class Strings
{
    internal static string Locale { get; set; } = Environment.GetEnvironmentVariable("TASKBARKIT_LANGUAGE") == "ru" ? "ru" : "en";
    internal static string Pick(string english, string russian) => Locale == "ru" ? russian : english;
}
