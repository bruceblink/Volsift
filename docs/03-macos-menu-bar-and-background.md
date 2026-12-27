# macOS Dock、菜单栏与后台运行设计

## 范围与名称

| 名称 | 职责 | 边界 |
| --- | --- | --- |
| Dock 图标 | macOS 根据应用包资源显示 Volsift 的彩色品牌图标 | 图标不控制后台任务 |
| 菜单栏图标（`NSStatusItem`） | 显示轻量图标和操作菜单 | 菜单栏空间不足时，系统可能不显示图标 |
| 后台运行 | 关闭窗口后保留应用进程和已有任务 | 退出应用时结束后台运行 |
| 登录启动（`SMAppService.mainApp`） | 用户开启后，向系统注册主应用 | 注册结果和系统设置决定实际启动状态 |

本设计适用于 macOS 独立分发。Windows 和 Linux 的行为另行设计。现有清理执行器、收据和恢复流程继续生效。

## 现状与图标

`build-debug-app.sh` 和 `build-development-dmg.sh` 调用 `build-app-icon.sh`。该脚本使用 `render-app-icon.py` 生成多尺寸图标，并用 `iconutil` 生成 `Contents/Resources/Volsift.icns`。`write-info-plist.py` 将 `CFBundleIconFile` 指向该文件。系统通过应用包资源读取图标。

直接运行 `target/debug/volsift-desktop` 不会经过应用包资源链路。开发验收应启动 `Volsift.app`，在 Dock 和 Finder 中检查实际显示。若应用包图标仍不正确，先核对启动的包路径、`Info.plist` 和 `Volsift.icns`，再检查图标内容与系统显示。不要改动用户固定在 Dock 的其他应用。

沿用侧栏蓝青三层图形和现有彩色应用图标。菜单栏使用同一轮廓的单色透明模板图，设置 `NSImage.isTemplate`，由系统处理浅色和深色外观。小尺寸需保留层间空隙，避免线条粘连。图标应有可访问名称 `Volsift`。

## 菜单与窗口

在 macOS 主线程创建并持有 `NSStatusItem`，通过 `NSStatusBar.system` 添加。按钮关联原生 `NSMenu`。菜单提供显示窗口、后台状态、暂停或恢复后台扫描、退出应用。状态文字区分等待、扫描中、发现候选和失败。无后台任务时显示对应状态。

关闭窗口后，应用保留事件循环和状态项。用户可从菜单或 Dock 重新打开窗口。已有窗口应恢复并激活，避免打开重复窗口。用户退出时停止定时器，取消可取消的扫描，等待正在执行的清理任务安全结束，并保留收据。系统未显示菜单栏图标时，Dock 和应用内设置仍提供入口。

GPUI 0.3.0 提供 `Window::on_window_should_close`、`App::hide`、`on_reopen` 和 `on_app_quit`。首次实现先验证关闭按钮的回调返回 `false` 后，调用 `App::hide` 是否能收起窗口并保留原窗口及 `DiskloomApp` 实体。通过菜单或 Dock 激活时，验证原报告、选择和滚动位置仍在。若平台行为不满足要求，再核对原生窗口隐藏接口。关闭与退出须分开处理。显式退出遇到执行中的清理时，先提示用户，按现有取消和收据流程完成安全退出。

保存生命周期回调所需的订阅和窗口句柄。AppKit 适配层负责状态项和系统事件，将操作交给应用状态处理。启动开关和扫描设置使用现有设置存储。重启后核对已保存值与系统登录项状态；保存失败时显示错误并保留原值。上述接口路径仍需在实现阶段验证。

## 后台扫描与清理

后台扫描默认关闭。开启后，应用主进程使用用户明确选择且当前仍有效的扫描目录、已保存的扫描限制和隐藏目录设置。复用现有只读扫描任务。上一次扫描未退出、清理正在执行或目录失效时跳过本次扫描并显示原因。休眠唤醒后不补跑积累的多次任务。停止或暂停应取消后续调度，已有扫描按现有取消机制处理。应用退出后停止扫描。

用户已选择后台定时只读扫描。发现候选后更新菜单栏状态并提醒用户。用户打开应用后进入现有清理预览，复核清单，再单独确认实际清理。后台调度只调用扫描流程，不调用清理执行器，不新增清理规则或后台文件写入权限。报告不完整或目录失效时展示原因。没有候选时不发送发现项提醒。

登录启动默认关闭。用户选择启用时使用 `SMAppService.mainApp.register()`，读取系统返回的状态并展示失败或待批准结果。关闭时调用 `unregister()`。系统设置可以改变注册状态，应用启动及设置页打开时应重新读取。登录启动后可以在没有窗口时保留菜单栏入口，后台扫描仍须满足已保存的设置和目录条件。

## 实现与本机验收

1. **应用图标**。核对应用包图标和模板图。使用当前打包脚本构建开发应用包，检查图标资源、签名状态与真实 Dock 和菜单栏显示。
2. **菜单和窗口**。接入状态项和窗口生命周期。检查关闭、重新显示、重复打开和退出，确认只存在一个应用进程。检查浅色与深色外观及键盘菜单操作。
3. **登录启动**。接入设置开关，默认关闭。核对系统注册状态、失败提示和关闭后的注销结果。验证登录启动后可通过菜单打开窗口。
4. **后台扫描**。接入扫描设置和调度。用独立临时目录验证扫描、暂停、恢复、取消、目录失效及失败提示。核对文件内容保持不变。验证运行中不会重复启动扫描。
5. **提醒和复核**。用真实临时目录产生候选，检查提醒可打开对应报告。验证后台没有启动清理，用户仍须复核清单并独立确认实际清理。检查无候选时不发送发现项提醒。

## 系统接口依据

- [应用包图标字段](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleiconfile)
- [菜单栏状态项](https://developer.apple.com/documentation/appkit/nsstatusitem)
- [模板图属性](https://developer.apple.com/documentation/appkit/nsimage/istemplate)
- [最后一个窗口关闭后的行为](https://developer.apple.com/documentation/appkit/nsapplicationdelegate/applicationshouldterminateafterlastwindowclosed(_:))
- [主应用登录项](https://developer.apple.com/documentation/servicemanagement/smappservice/mainapp)
- [登录项注册结果](https://developer.apple.com/documentation/servicemanagement/smappservice/register())
