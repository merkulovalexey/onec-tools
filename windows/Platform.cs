using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using Microsoft.Win32;

namespace V8ToolUi;

/// <summary>Установленная платформа: каталог bin и адрес агента, если на ней работает служба сервера 1С.</summary>
public sealed class Platform
{
    public string Bin = "";
    public string? Agent;

    public string Version => Path.GetFileName(Path.GetDirectoryName(Bin)!);
    public string Designer => Path.Combine(Bin, "1cv8.exe");
    public string Rac => Path.Combine(Bin, "rac.exe");
    public override string ToString() => Agent == null ? Version : Version + " — служба сервера 1С";

    /// <summary>Сначала платформа службы сервера, затем остальные от новых к старым.</summary>
    public static List<Platform> Find()
    {
        var agents = Agents();
        var roots = new[] { Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86 }
            .Select(f => Path.Combine(Environment.GetFolderPath(f), "1cv8"))
            .Where(Directory.Exists);
        var bins = roots.SelectMany(Directory.GetDirectories).Select(d => Path.Combine(d, "bin")).Concat(agents.Keys);
        return bins
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Where(b => File.Exists(Path.Combine(b, "1cv8.exe")))
            .Select(b => new Platform { Bin = b, Agent = agents.TryGetValue(b, out var a) ? a : null })
            .OrderBy(p => p.Agent == null)
            .ThenByDescending(p => System.Version.TryParse(p.Version, out var v) ? v : new Version())
            .ToList();
    }

    /// <summary>Платформа из настроек, даже если её каталог нестандартный.</summary>
    public static Platform At(string bin) =>
        Find().FirstOrDefault(p => p.Bin.Equals(bin, StringComparison.OrdinalIgnoreCase)) ?? new Platform { Bin = bin };

    static Dictionary<string, string> Agents()
    {
        var found = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        using var services = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services");
        foreach (var name in services?.GetSubKeyNames() ?? new string[0])
        {
            using var key = services!.OpenSubKey(name);
            var m = Regex.Match(key?.GetValue("ImagePath") as string ?? "", @"^""?(.+)\\ragent\.exe""?(.*)$", RegexOptions.IgnoreCase);
            if (!m.Success) continue;
            var port = Regex.Match(m.Groups[2].Value, @"[-/]port\s+(\d+)", RegexOptions.IgnoreCase);
            found[m.Groups[1].Value] = "localhost:" + (port.Success ? port.Groups[1].Value : "1540");
        }
        return found;
    }

    /// <summary>Агент для сервера из настроек: своя служба или порт по умолчанию на другой машине.</summary>
    public string AgentOf(string server)
    {
        var host = server.Split(':')[0];
        var own = host.Equals("localhost", StringComparison.OrdinalIgnoreCase)
            || host.Equals(Environment.MachineName, StringComparison.OrdinalIgnoreCase);
        return own && Agent != null ? Agent : host + ":1540";
    }
}
