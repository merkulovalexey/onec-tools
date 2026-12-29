using System;
using System.IO;
using System.Linq;

namespace V8ToolUi;

/// <summary>Базы, которые разрешено обновлять на этой машине. Тот же список проверяет v8tool, поэтому обойти окно нельзя.</summary>
static class Allowed
{
    static string FilePath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "v8tool", "allowed.txt");

    public static bool Contains(string name) => File.Exists(FilePath)
        && File.ReadAllLines(FilePath).Any(l => l.Trim().Equals(name, StringComparison.OrdinalIgnoreCase));

    public static void Add(string name)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
            var old = File.Exists(FilePath) ? File.ReadAllText(FilePath) : "";
            var gap = old == "" || old.EndsWith("\n") ? "" : Environment.NewLine;
            File.AppendAllText(FilePath, gap + name + Environment.NewLine);
        }
        catch (UnauthorizedAccessException)
        {
            throw new UserError($"Нет прав изменить список разрешённых баз {FilePath}. Попросите администратора добавить строку {name}");
        }
    }
}
