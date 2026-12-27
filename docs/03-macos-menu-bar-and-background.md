# macOS Dock、菜单栏与后台运行

## 名称与范围

| 名称 | 职责与边界 |
| --- | --- |
| Dock 图标 | macOS 从应用包资源读取彩色品牌图标。图标不控制后台任务。 |
| 菜单栏图标（`NSStatusItem`） | 显示轻量图标和操作菜单。系统空间不足时可能不显示。 |
| 后台运行 | 关闭窗口后保留应用进程。退出应用时停止调度。 |
| 登录启动（`SMAppService.mainApp`） | 用户显式开启后向系统注册。实际状态由系统返回。 |
| 后台只读扫描 | 使用已保存的有效默认范围。发现候选时可提醒用户打开报告。 |

本说明适用于 macOS 独立分发。Windows 和 Linux 的后台能力按[三平台统一开发路线](prototype-feature-roadmap.md)另行验收。

## 当前实现

应用包脚本使用 `build-app-icon.sh`、`render-app-icon.py` 和 `iconutil` 生成图标。`write-info-plist.py` 将 `CFBundleIconFile` 指向包内 `Volsift.icns`。直接运行二进制不会加载应用包的完整图标资源。验收时启动 Volsift.app，核对实际 Dock 和 Finder 显示。

菜单栏使用单色透明模板图，并设置 `NSImage.isTemplate`。菜单提供显示窗口、查看后台状态、暂停或恢复扫描和退出。关闭窗口时隐藏已有窗口，菜单与 Dock 重新打开同一窗口。状态项创建失败时保留系统正常关闭行为。

登录启动和后台扫描分别在设置中开启。登录项通过 `SMAppService` 注册或注销，界面显示系统状态和待批准结果。系统设置可更改登录状态，应用重新读取时以系统结果为准。后台扫描须先保存有效默认目录，按 24 小时间隔调度。使用已保存的扫描限制和隐藏目录设置。已有任务运行、目录失效或退出中时不重复调度。

后台结果只用于只读报告。用户允许通知后，有候选时可发送提醒。用户也可通过菜单查看结果。暂停和退出取消可取消的任务，取消后不自动恢复。后台不调用清理执行器。用户处理文件仍须复核和单独确认。

## 验收边界

本机实测范围和未完成项见 [macOS 后台本地验收记录](qa/2026-12-27-macos-background-local.md)。

已有代码不表示所有系统交互均已完成验收。分别检查下列真实行为并记录候选版本和结果。

- 使用应用包检查 Dock、Finder、浅色与深色菜单栏图标，以及键盘菜单操作。
- 关闭、重新显示和重复打开窗口，检查报告、选择和滚动位置，确认没有重复进程。退出时检查任务取消和收据保留。
- 在系统设置中核对登录项注册、待批准和注销。注销后登录，检查后台启动及菜单恢复。
- 使用独立测试目录验证后台扫描、暂停、取消、权限拒绝和目录失效，确认文件未变且没有重复任务。
- 验证通知许可、通知展示和点击后打开对应报告。无候选时不发送发现项提醒。未执行的真实交互保持未验收。

## 系统接口

- [应用包图标字段](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleiconfile)
- [菜单栏状态项](https://developer.apple.com/documentation/appkit/nsstatusitem)
- [模板图属性](https://developer.apple.com/documentation/appkit/nsimage/istemplate)
- [最后一个窗口关闭后的行为](https://developer.apple.com/documentation/appkit/nsapplicationdelegate/applicationshouldterminateafterlastwindowclosed(_:))
- [主应用登录项](https://developer.apple.com/documentation/servicemanagement/smappservice/mainapp)
- [登录项注册结果](https://developer.apple.com/documentation/servicemanagement/smappservice/register())
