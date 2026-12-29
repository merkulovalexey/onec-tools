using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Web.Script.Serialization;

namespace V8ToolUi;

/// <summary>Настройки текущего пользователя Windows. Пароль и токен зашифрованы его ключом (DPAPI).</summary>
public sealed class Settings
{
    public string Server { get; set; } = "localhost";
    /// <summary>Каталог bin выбранной платформы.</summary>
    public string Platform { get; set; } = "";
    public string Base { get; set; } = "";
    public string User { get; set; } = "";
    public string PasswordData { get; set; } = "";
    public string GitLabUrl { get; set; } = "";
    public string Project { get; set; } = "";
    public string TokenData { get; set; } = "";

    /// <summary>За сколько минут предупреждать о завершении сеансов.</summary>
    public int WarnMinutes { get; set; } = 5;
    public bool MakeCopy { get; set; } = true;
    public string CopyFolder { get; set; } = "";
    /// <summary>Расширения, с которых сняли галочку: `сервер\база|имя`.</summary>
    public List<string> Skipped { get; set; } = new();

    /// <summary>Искать новые версии программы при запуске.</summary>
    public bool CheckUpdates { get; set; }

    [ScriptIgnore]
    public string Password { get => Decrypt(PasswordData); set => PasswordData = Encrypt(value); }
    [ScriptIgnore]
    public string Token { get => Decrypt(TokenData); set => TokenData = Encrypt(value); }

    [ScriptIgnore]
    public bool BaseReady => Server != "" && Platform != "" && Base != "";
    [ScriptIgnore]
    public bool GitLabReady => GitLabUrl != "" && Project != "" && TokenData != "";

    static string FilePath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "v8tool-ui", "settings.json");

    public static Settings Load() =>
        File.Exists(FilePath) ? new JavaScriptSerializer().Deserialize<Settings>(File.ReadAllText(FilePath)) : new Settings();

    public void Save()
    {
        Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
        var tmp = FilePath + ".tmp";
        File.WriteAllText(tmp, new JavaScriptSerializer().Serialize(this));
        File.Copy(tmp, FilePath, true);
        File.Delete(tmp);
    }

    static string Encrypt(string s) => s == ""
        ? ""
        : Convert.ToBase64String(ProtectedData.Protect(Encoding.UTF8.GetBytes(s), null, DataProtectionScope.CurrentUser));

    static string Decrypt(string s)
    {
        if (s == "") return "";
        try
        {
            return Encoding.UTF8.GetString(ProtectedData.Unprotect(Convert.FromBase64String(s), null, DataProtectionScope.CurrentUser));
        }
        catch (Exception e) when (e is CryptographicException or FormatException)
        {
            throw new UserError("Не удалось расшифровать пароль или токен: настройки созданы другим пользователем Windows. Введите их заново.");
        }
    }
}
