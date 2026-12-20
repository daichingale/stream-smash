using System.Drawing;
using System.Windows.Forms;

static class StudioColors
{
    public static readonly Color Background = Color.FromArgb(233, 239, 245);
    public static readonly Color Panel = Color.FromArgb(251, 252, 254);
    static readonly Color Field = Color.White;
    static readonly Color Text = Color.FromArgb(24, 37, 59);
    static readonly Color Border = Color.FromArgb(193, 206, 218);
    public static readonly Color Accent = Color.FromArgb(0, 100, 94);

    public static readonly Color Ink = Color.FromArgb(16, 30, 48);
    public static readonly Color Mint = Color.FromArgb(104, 235, 203);

    public static void Tab(Button button, bool active)
    {
        button.BackColor = active ? Ink : Background;
        button.ForeColor = active ? Color.White : Text;
        button.FlatAppearance.BorderSize = 0;
        button.FlatAppearance.MouseOverBackColor = active ? Accent : Color.FromArgb(216, 229, 235);
    }

    public static void Apply(Control control)
    {
        control.ForeColor = Equals(control.Tag, "section") ? Accent : Text;
        if (control is Button) {
            var button = (Button)control;
            button.FlatStyle = FlatStyle.Flat;
            button.Cursor = Cursors.Hand;
            button.BackColor = Field;
            button.FlatAppearance.BorderColor = Border;
            button.Padding = new Padding(5, 2, 5, 2);
        } else if (control is TextBox || control is ComboBox || control is NumericUpDown) {
            control.BackColor = Field;
            if (control is ComboBox) ((ComboBox)control).FlatStyle = FlatStyle.Standard;
            if (control is NumericUpDown) {
                foreach (Control child in control.Controls) {
                    child.BackColor = Field;
                    child.ForeColor = Text;
                }
            }
        }
        foreach (Control child in control.Controls) Apply(child);
    }

    public static void Primary(Button button)
    {
        button.BackColor = Accent;
        button.ForeColor = Color.White;
        button.FlatAppearance.BorderColor = Accent;
    }
}
