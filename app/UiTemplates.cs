using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Markup;
using System.Windows.Media;

namespace AsymApp
{
    public static class UiTemplates
    {
        private static string Hex(SolidColorBrush b)
        {
            var c = b.Color;
            return string.Format("#{0:X2}{1:X2}{2:X2}", c.R, c.G, c.B);
        }

        // 1. Flat Windows 11 ListViewItem (eliminates Win7 Aero2 half-white hover & 2-tone blue gloss!)
        public static Style CreateListViewItemStyle(AppPalette pal)
        {
            string hoverBg = pal.IsDark ? "#2A2A2A" : "#EBEBEB";
            string selBg = pal.IsDark ? "#1E3A58" : "#CCE8FF";
            string selHovBg = pal.IsDark ? "#26486C" : "#B8DEFF";
            string selBd = pal.IsDark ? "#3B82C4" : "#6CB4EE";
            string fg = Hex(pal.Text);

            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='ListViewItem'>
    <Setter Property='Foreground' Value='" + fg + @"'/>
    <Setter Property='Background' Value='Transparent'/>
    <Setter Property='BorderBrush' Value='Transparent'/>
    <Setter Property='BorderThickness' Value='1'/>
    <Setter Property='Padding' Value='4,3,4,3'/>
    <Setter Property='Margin' Value='2,1,2,0'/>
    <Setter Property='HorizontalAlignment' Value='Left'/>
    <Setter Property='HorizontalContentAlignment' Value='Left'/>
    <Setter Property='FocusVisualStyle' Value='{x:Null}'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='ListViewItem'>
                <Border x:Name='RowBd'
                        Background='{TemplateBinding Background}'
                        BorderBrush='{TemplateBinding BorderBrush}'
                        BorderThickness='{TemplateBinding BorderThickness}'
                        CornerRadius='4'
                        Padding='{TemplateBinding Padding}'
                        SnapsToDevicePixels='True'>
                    <GridViewRowPresenter VerticalAlignment='Center' SnapsToDevicePixels='True'/>
                </Border>
                <ControlTemplate.Triggers>
                    <Trigger Property='IsMouseOver' Value='True'>
                        <Setter TargetName='RowBd' Property='Background' Value='" + hoverBg + @"'/>
                    </Trigger>
                    <Trigger Property='IsSelected' Value='True'>
                        <Setter TargetName='RowBd' Property='Background' Value='" + selBg + @"'/>
                        <Setter TargetName='RowBd' Property='BorderBrush' Value='" + selBd + @"'/>
                    </Trigger>
                    <MultiTrigger>
                        <MultiTrigger.Conditions>
                            <Condition Property='IsSelected' Value='True'/>
                            <Condition Property='IsMouseOver' Value='True'/>
                        </MultiTrigger.Conditions>
                        <Setter TargetName='RowBd' Property='Background' Value='" + selHovBg + @"'/>
                        <Setter TargetName='RowBd' Property='BorderBrush' Value='" + selBd + @"'/>
                    </MultiTrigger>
                </ControlTemplate.Triggers>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }

        // 2. Flat Windows 11 TreeViewItem with crisp left accent bar + active selection pill
        public static Style CreateTreeViewItemStyle(AppPalette pal)
        {
            string fg = Hex(pal.Text);
            string muted = Hex(pal.SubText);
            string hoverBg = pal.IsDark ? "#2A2A2A" : "#EAEAEA";
            string selBg = pal.IsDark ? "#1E3A58" : "#DCEEFF";
            string selBd = pal.IsDark ? "#2F5A84" : "#99C9F5";
            string accent = Hex(pal.Accent);

            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='TreeViewItem'>
    <Setter Property='Foreground' Value='" + fg + @"'/>
    <Setter Property='Background' Value='Transparent'/>
    <Setter Property='FocusVisualStyle' Value='{x:Null}'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='TreeViewItem'>
                <StackPanel>
                    <Border x:Name='Bd'
                            Background='Transparent'
                            BorderBrush='Transparent'
                            BorderThickness='1'
                            CornerRadius='5'
                            Margin='2,1,4,1'
                            Padding='4,4,6,4'
                            SnapsToDevicePixels='True'>
                        <Grid>
                            <Grid.ColumnDefinitions>
                                <ColumnDefinition Width='6'/>
                                <ColumnDefinition Width='16'/>
                                <ColumnDefinition Width='*'/>
                            </Grid.ColumnDefinitions>
                            <Border x:Name='AccBar'
                                    Grid.Column='0'
                                    Width='3' Height='14'
                                    CornerRadius='1.5'
                                    HorizontalAlignment='Left'
                                    VerticalAlignment='Center'
                                    Background='" + accent + @"'
                                    Visibility='Collapsed'/>
                            <ToggleButton x:Name='Expander'
                                          Grid.Column='1'
                                          Width='14' Height='14'
                                          ClickMode='Press'
                                          Focusable='False'
                                          IsChecked='{Binding IsExpanded, RelativeSource={RelativeSource TemplatedParent}}'>
                                <ToggleButton.Template>
                                    <ControlTemplate TargetType='ToggleButton'>
                                        <Border Background='Transparent' Width='14' Height='14'>
                                            <Path x:Name='Arrow'
                                                  HorizontalAlignment='Center'
                                                  VerticalAlignment='Center'
                                                  Fill='" + muted + @"'
                                                  Data='M 0 0 L 4 4 L 0 8 Z'/>
                                        </Border>
                                        <ControlTemplate.Triggers>
                                            <Trigger Property='IsChecked' Value='True'>
                                                <Setter TargetName='Arrow' Property='Data' Value='M 0 2 L 8 2 L 4 6 Z'/>
                                            </Trigger>
                                        </ControlTemplate.Triggers>
                                    </ControlTemplate>
                                </ToggleButton.Template>
                            </ToggleButton>
                            <ContentPresenter x:Name='PART_Header'
                                              Grid.Column='2'
                                              ContentSource='Header'
                                              VerticalAlignment='Center'
                                              HorizontalAlignment='Stretch'/>
                        </Grid>
                    </Border>
                    <ItemsPresenter x:Name='ItemsHost' Margin='12,0,0,0'/>
                </StackPanel>
                <ControlTemplate.Triggers>
                    <Trigger Property='HasItems' Value='False'>
                        <Setter TargetName='Expander' Property='Visibility' Value='Hidden'/>
                    </Trigger>
                    <Trigger Property='IsExpanded' Value='False'>
                        <Setter TargetName='ItemsHost' Property='Visibility' Value='Collapsed'/>
                    </Trigger>
                    <Trigger SourceName='Bd' Property='IsMouseOver' Value='True'>
                        <Setter TargetName='Bd' Property='Background' Value='" + hoverBg + @"'/>
                    </Trigger>
                    <Trigger Property='IsSelected' Value='True'>
                        <Setter TargetName='Bd' Property='Background' Value='" + selBg + @"'/>
                        <Setter TargetName='Bd' Property='BorderBrush' Value='" + selBd + @"'/>
                        <Setter TargetName='AccBar' Property='Visibility' Value='Visible'/>
                    </Trigger>
                </ControlTemplate.Triggers>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }

        // 3. Dark/Light ContextMenu ControlTemplate (ZERO bright white Win7 popups in Dark Mode!)
        public static Style CreateContextMenuStyle(AppPalette pal)
        {
            string bg = pal.IsDark ? "#252525" : "#FFFFFF";
            string bd = pal.IsDark ? "#3D3D3D" : "#D4D4D4";
            string fg = Hex(pal.Text);

            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='ContextMenu'>
    <Setter Property='Background' Value='" + bg + @"'/>
    <Setter Property='Foreground' Value='" + fg + @"'/>
    <Setter Property='BorderBrush' Value='" + bd + @"'/>
    <Setter Property='BorderThickness' Value='1'/>
    <Setter Property='Padding' Value='4'/>
    <Setter Property='HasDropShadow' Value='True'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='ContextMenu'>
                <Border Background='{TemplateBinding Background}'
                        BorderBrush='{TemplateBinding BorderBrush}'
                        BorderThickness='{TemplateBinding BorderThickness}'
                        CornerRadius='6'
                        Padding='{TemplateBinding Padding}'
                        SnapsToDevicePixels='True'>
                    <StackPanel IsItemsHost='True' KeyboardNavigation.DirectionalNavigation='Cycle'/>
                </Border>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }

        // 4. Dark/Light MenuItem Style (handles BOTH Top Menu Bar dropdowns AND ContextMenu items!)
        public static Style CreateMenuItemStyle(AppPalette pal)
        {
            string fg = Hex(pal.Text);
            string muted = Hex(pal.Muted);
            string hoverBg = pal.IsDark ? "#353535" : "#EAEAEA";
            string popBg = pal.IsDark ? "#252525" : "#FFFFFF";
            string popBd = pal.IsDark ? "#3D3D3D" : "#D4D4D4";

            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='MenuItem'>
    <Setter Property='Foreground' Value='" + fg + @"'/>
    <Setter Property='Background' Value='Transparent'/>
    <Setter Property='FontSize' Value='12.5'/>
    <Setter Property='SnapsToDevicePixels' Value='True'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='MenuItem'>
                <Border x:Name='Bd' Background='Transparent' CornerRadius='4' Margin='2,1,2,1' Padding='10,6,14,6' MinWidth='185'>
                    <Grid>
                        <Grid.ColumnDefinitions>
                            <ColumnDefinition Width='*'/>
                            <ColumnDefinition Width='Auto'/>
                        </Grid.ColumnDefinitions>
                        <ContentPresenter Grid.Column='0' ContentSource='Header' RecognizesAccessKey='True' VerticalAlignment='Center'/>
                        <TextBlock Grid.Column='1' Text='{TemplateBinding InputGestureText}' Foreground='" + muted + @"' Margin='18,0,0,0' VerticalAlignment='Center' FontSize='11.5'/>
                    </Grid>
                </Border>
                <ControlTemplate.Triggers>
                    <Trigger Property='IsHighlighted' Value='True'>
                        <Setter TargetName='Bd' Property='Background' Value='" + hoverBg + @"'/>
                    </Trigger>
                    <Trigger Property='IsEnabled' Value='False'>
                        <Setter Property='Foreground' Value='" + muted + @"'/>
                    </Trigger>
                </ControlTemplate.Triggers>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
    <Style.Triggers>
        <Trigger Property='Role' Value='TopLevelHeader'>
            <Setter Property='Template'>
                <Setter.Value>
                    <ControlTemplate TargetType='MenuItem'>
                        <Grid>
                            <Border x:Name='TopBd' Background='Transparent' CornerRadius='4' Padding='9,4,9,4' Margin='1,0,1,0'>
                                <ContentPresenter ContentSource='Header' RecognizesAccessKey='True' VerticalAlignment='Center'/>
                            </Border>
                            <Popup x:Name='PART_Popup' Placement='Bottom' IsOpen='{TemplateBinding IsSubmenuOpen}' AllowsTransparency='True' Focusable='False' PopupAnimation='Fade'>
                                <Border Background='" + popBg + @"' BorderBrush='" + popBd + @"' BorderThickness='1' CornerRadius='6' Padding='4' Margin='0,2,0,0'>
                                    <StackPanel IsItemsHost='True' KeyboardNavigation.DirectionalNavigation='Cycle'/>
                                </Border>
                            </Popup>
                        </Grid>
                        <ControlTemplate.Triggers>
                            <Trigger Property='IsHighlighted' Value='True'>
                                <Setter TargetName='TopBd' Property='Background' Value='" + hoverBg + @"'/>
                            </Trigger>
                            <Trigger Property='IsSubmenuOpen' Value='True'>
                                <Setter TargetName='TopBd' Property='Background' Value='" + hoverBg + @"'/>
                            </Trigger>
                        </ControlTemplate.Triggers>
                    </ControlTemplate>
                </Setter.Value>
            </Setter>
        </Trigger>
    </Style.Triggers>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }

        // 5. Dark/Light Menu Separator
        public static Style CreateSeparatorStyle(AppPalette pal)
        {
            string line = pal.IsDark ? "#383838" : "#E2E2E2";
            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='Separator'>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='Separator'>
                <Border Height='1' Background='" + line + @"' Margin='8,4,8,4'/>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }

        // 6. Sleek Windows 11 ScrollBar (blends seamlessly into Dark & Light modes)
        public static Style CreateScrollBarStyle(AppPalette pal)
        {
            string track = pal.IsDark ? "#1C1C1C" : "#F3F3F3";
            string thumb = pal.IsDark ? "#454545" : "#C4C4C4";
            string thumbHov = pal.IsDark ? "#5E5E5E" : "#9E9E9E";

            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='ScrollBar'>
    <Setter Property='Background' Value='" + track + @"'/>
    <Setter Property='Width' Value='10'/>
    <Setter Property='MinWidth' Value='10'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='ScrollBar'>
                <Grid Background='{TemplateBinding Background}' SnapsToDevicePixels='True'>
                    <Track x:Name='PART_Track' IsDirectionReversed='True'>
                        <Track.DecreaseRepeatButton>
                            <RepeatButton Command='ScrollBar.PageUpCommand' Opacity='0' Focusable='False'/>
                        </Track.DecreaseRepeatButton>
                        <Track.Thumb>
                            <Thumb>
                                <Thumb.Template>
                                    <ControlTemplate TargetType='Thumb'>
                                        <Border x:Name='Tb' Background='" + thumb + @"' CornerRadius='4' Margin='2,2,2,2'/>
                                        <ControlTemplate.Triggers>
                                            <Trigger Property='IsMouseOver' Value='True'>
                                                <Setter TargetName='Tb' Property='Background' Value='" + thumbHov + @"'/>
                                            </Trigger>
                                        </ControlTemplate.Triggers>
                                    </ControlTemplate>
                                </Thumb.Template>
                            </Thumb>
                        </Track.Thumb>
                        <Track.IncreaseRepeatButton>
                            <RepeatButton Command='ScrollBar.PageDownCommand' Opacity='0' Focusable='False'/>
                        </Track.IncreaseRepeatButton>
                    </Track>
                </Grid>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
    <Style.Triggers>
        <Trigger Property='Orientation' Value='Horizontal'>
            <Setter Property='Width' Value='Auto'/>
            <Setter Property='MinWidth' Value='0'/>
            <Setter Property='Height' Value='10'/>
            <Setter Property='MinHeight' Value='10'/>
            <Setter Property='Template'>
                <Setter.Value>
                    <ControlTemplate TargetType='ScrollBar'>
                        <Grid Background='{TemplateBinding Background}' SnapsToDevicePixels='True'>
                            <Track x:Name='PART_Track' IsDirectionReversed='False'>
                                <Track.DecreaseRepeatButton>
                                    <RepeatButton Command='ScrollBar.PageLeftCommand' Opacity='0' Focusable='False'/>
                                </Track.DecreaseRepeatButton>
                                <Track.Thumb>
                                    <Thumb>
                                        <Thumb.Template>
                                            <ControlTemplate TargetType='Thumb'>
                                                <Border x:Name='Tb' Background='" + thumb + @"' CornerRadius='4' Margin='2,2,2,2'/>
                                                <ControlTemplate.Triggers>
                                                    <Trigger Property='IsMouseOver' Value='True'>
                                                        <Setter TargetName='Tb' Property='Background' Value='" + thumbHov + @"'/>
                                                    </Trigger>
                                                </ControlTemplate.Triggers>
                                            </ControlTemplate>
                                        </Thumb.Template>
                                    </Thumb>
                                </Track.Thumb>
                                <Track.IncreaseRepeatButton>
                                    <RepeatButton Command='ScrollBar.PageRightCommand' Opacity='0' Focusable='False'/>
                                </Track.IncreaseRepeatButton>
                            </Track>
                        </Grid>
                    </ControlTemplate>
                </Setter.Value>
            </Setter>
        </Trigger>
    </Style.Triggers>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }
        // 7. Flat Windows 11 ComboBox & ComboBoxItem (eliminates ugly white Aero2 dropdowns in Dark Mode!)
        public static Style CreateComboBoxItemStyle(AppPalette pal)
        {
            string fg = Hex(pal.Text);
            string hov = pal.IsDark ? "#333333" : "#EAEAEA";
            string sel = pal.IsDark ? "#1E3A58" : "#CCE8FF";
            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='ComboBoxItem'>
    <Setter Property='Foreground' Value='" + fg + @"'/>
    <Setter Property='Background' Value='Transparent'/>
    <Setter Property='Padding' Value='10,6,10,6'/>
    <Setter Property='SnapsToDevicePixels' Value='True'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='ComboBoxItem'>
                <Border x:Name='Bd' Background='{TemplateBinding Background}' CornerRadius='4' Margin='2,1,2,1' Padding='{TemplateBinding Padding}'>
                    <ContentPresenter VerticalAlignment='Center'/>
                </Border>
                <ControlTemplate.Triggers>
                    <Trigger Property='IsHighlighted' Value='True'>
                        <Setter TargetName='Bd' Property='Background' Value='" + hov + @"'/>
                    </Trigger>
                    <Trigger Property='IsSelected' Value='True'>
                        <Setter TargetName='Bd' Property='Background' Value='" + sel + @"'/>
                    </Trigger>
                </ControlTemplate.Triggers>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }

        public static Style CreateComboBoxStyle(AppPalette pal)
        {
            string bg = pal.IsDark ? "#1E1E1E" : "#FFFFFF";
            string hovBg = pal.IsDark ? "#282828" : "#F5F5F5";
            string bd = pal.IsDark ? "#3C3C3C" : "#CCCCCC";
            string focusBd = Hex(pal.Accent);
            string popBg = pal.IsDark ? "#242424" : "#FFFFFF";
            string fg = Hex(pal.Text);
            string arrow = Hex(pal.SubText);

            string xaml =
@"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'
         TargetType='ComboBox'>
    <Setter Property='Foreground' Value='" + fg + @"'/>
    <Setter Property='Background' Value='" + bg + @"'/>
    <Setter Property='BorderBrush' Value='" + bd + @"'/>
    <Setter Property='BorderThickness' Value='1'/>
    <Setter Property='Padding' Value='10,0,28,0'/>
    <Setter Property='VerticalContentAlignment' Value='Center'/>
    <Setter Property='SnapsToDevicePixels' Value='True'/>
    <Setter Property='Template'>
        <Setter.Value>
            <ControlTemplate TargetType='ComboBox'>
                <Grid>
                    <ToggleButton x:Name='ToggleButton'
                                  Focusable='False'
                                  ClickMode='Press'
                                  IsChecked='{Binding IsDropDownOpen, Mode=TwoWay, RelativeSource={RelativeSource TemplatedParent}}'>
                        <ToggleButton.Template>
                            <ControlTemplate TargetType='ToggleButton'>
                                <Border x:Name='BoxBd'
                                        Background='" + bg + @"'
                                        BorderBrush='" + bd + @"'
                                        BorderThickness='1'
                                        CornerRadius='4'
                                        SnapsToDevicePixels='True'>
                                    <Grid>
                                        <Grid.ColumnDefinitions>
                                            <ColumnDefinition Width='*'/>
                                            <ColumnDefinition Width='26'/>
                                        </Grid.ColumnDefinitions>
                                        <Path Grid.Column='1'
                                              HorizontalAlignment='Center'
                                              VerticalAlignment='Center'
                                              Data='M 0 0 L 4.5 4.5 L 9 0'
                                              Stroke='" + arrow + @"'
                                              StrokeThickness='1.5'
                                              StrokeStartLineCap='Round'
                                              StrokeEndLineCap='Round'/>
                                    </Grid>
                                </Border>
                                <ControlTemplate.Triggers>
                                    <Trigger Property='IsMouseOver' Value='True'>
                                        <Setter TargetName='BoxBd' Property='Background' Value='" + hovBg + @"'/>
                                    </Trigger>
                                    <Trigger Property='IsChecked' Value='True'>
                                        <Setter TargetName='BoxBd' Property='BorderBrush' Value='" + focusBd + @"'/>
                                    </Trigger>
                                </ControlTemplate.Triggers>
                            </ControlTemplate>
                        </ToggleButton.Template>
                    </ToggleButton>
                    <ContentPresenter x:Name='ContentSite'
                                      IsHitTestVisible='False'
                                      Content='{TemplateBinding SelectionBoxItem}'
                                      ContentTemplate='{TemplateBinding SelectionBoxItemTemplate}'
                                      Margin='10,0,28,0'
                                      VerticalAlignment='Center'
                                      HorizontalAlignment='Left'/>
                    <Popup x:Name='Popup'
                           Placement='Bottom'
                           IsOpen='{TemplateBinding IsDropDownOpen}'
                           AllowsTransparency='True'
                           Focusable='False'
                           PopupAnimation='Slide'>
                        <Border MinWidth='{TemplateBinding ActualWidth}'
                                MaxHeight='{TemplateBinding MaxDropDownHeight}'
                                Background='" + popBg + @"'
                                BorderBrush='" + bd + @"'
                                BorderThickness='1'
                                CornerRadius='6'
                                Padding='3'
                                Margin='0,3,0,0'>
                            <ScrollViewer SnapsToDevicePixels='True'>
                                <StackPanel IsItemsHost='True' KeyboardNavigation.DirectionalNavigation='Contained'/>
                            </ScrollViewer>
                        </Border>
                    </Popup>
                </Grid>
            </ControlTemplate>
        </Setter.Value>
    </Setter>
</Style>";
            return (Style)XamlReader.Parse(xaml);
        }
    }
}
