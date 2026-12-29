using System;
using System.Drawing;
using System.Windows.Forms;

namespace V8ToolUi;

static class Ui
{
    public static void Error(IWin32Window? owner, Exception e) => MessageBox.Show(
        owner, e is UserError ? e.Message : e.ToString(), "Обновление 1С", MessageBoxButtons.OK, MessageBoxIcon.Error);

    public static Label Label(string text) => new()
    {
        Text = text, AutoSize = true, Anchor = AnchorStyles.Left, Margin = new Padding(3, 6, 8, 6),
    };

    public static Button Button(string text, EventHandler click)
    {
        var b = new Button
        {
            Text = text, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink, Padding = new Padding(6, 2, 6, 2),
            Anchor = AnchorStyles.Left,
        };
        b.Click += click;
        return b;
    }

    /// <summary>Поле на всю ширину своей колонки.</summary>
    public static T Wide<T>(T c) where T : Control
    {
        c.Anchor = AnchorStyles.Left | AnchorStyles.Right;
        return c;
    }

    public static void Setup(Form f, string text, Size size)
    {
        f.Text = text;
        f.Font = SystemFonts.MessageBoxFont;
        f.AutoScaleDimensions = new SizeF(96, 96);
        f.AutoScaleMode = AutoScaleMode.Dpi;
        f.ClientSize = size;
        f.MinimumSize = f.Size;
    }
}
