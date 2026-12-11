# 说明

![alt text](readme-img/Snipaste_2025-02-05_21-11-56.png)

`本项目使用 Tauri + Vue + TypeScript创建`

`⭐ 鉴于大部分学习者的需要将测试游戏的CE工程文件放置项目内`


使用 Vue 前端和 Rust 后端打造 FPS 透视
前端使用 `pixi.js` 进行绘制
后端封装内存读写工具，前端快速编写代码无需重启调试
Vue 前端与后端实时通讯获取内存数据并在前端渲染



## 运行命令
```bash
    # 安装依赖
	pnpm i

    # 运行项目
    pnpm tauri run
```

hack.ts 可用函数

```ts
findPidByName(进程名) // 通过进程名来查找进程pid

findProcessHandleByPid(进程PID) // 通过进程pid获取进程句柄

findWinhwndByPid(进程PID) // 通过进程pid查找主窗口句柄

findModuleBaseAddressByPid(进程PID,模块名) // 通过进程pid和模块名获取模块基址

getWindowInfoByWinhwnd(窗口句柄) // 通过窗口句柄获取窗口信息（通过Socket返回值）

readMemoryChain(唯一ID,进程句柄,内存地址,[偏移数组],数据大小) // 读取内存+多层偏移（通过Socket返回值）

writeMemory(进程句柄,内存地址,数据) // 写入原始字节

writeMemoryChain(进程句柄,基址,[偏移数组],数据) // 按指针链写入原始字节

writeU8 / writeU16 / writeI16 / writeU32 / writeI32 / writeU64 / writeI64 / writeF32 / writeF64(进程句柄,地址,值,[偏移数组]) // 写入对应数值

writeUtf8 / writeUtf16(进程句柄,地址,字符串,[偏移数组],是否添加结束符) // 写入字符串

byteOffset(内存数组，偏移，数据大小) // 内存偏移工具 offset使用数字为10进制 使用0x00为16进制

byteArrayToU32(内存数组) // 字节转整数

byteArrayToF32(内存数组) // 字节转浮点数

worldToScreen(世界坐标,相机矩阵,窗口信息) // 世界坐标转屏幕坐标

```



#### readMemoryChain函数使用 示例图片
![alt text](readme-img/image1.png)

### 内存写入

写入函数通过 Tauri 调用，返回 `{ address, bytesWritten }`。读取订阅仍使用 WebSocket。

```ts
import { writeU32, writeF32, writeMemory, writeMemoryChain } from './hack'

// 直接写入 32 位整数
await writeU32(processHandle, serverDll + 0x703d0c, 100)

// 直接写入浮点数
await writeF32(processHandle, engineDll + 0x6da960, 1.25)

// offsets 前的元素按指针解引用，最后一个元素作为最终偏移
await writeU32(processHandle, serverDll, 100, [0x0070a458, 0x384])

// 写入任意字节
await writeMemory(processHandle, address, new Uint8Array([0x90, 0x90, 0x90]))

// 指针链写入任意字节
await writeMemoryChain(processHandle, serverDll, [0x0070a458, 0x384], [0x01, 0x00, 0x00, 0x00])
```

写入失败会抛出包含 Win32 错误信息的异常。目标进程需要具备内存写入权限。

### 感谢以下作者

#### 快速查找矩阵工具 `非常推荐 ⭐⭐⭐⭐⭐`


作者B站主页:https://space.bilibili.com/73296699 哈呢猪

![img_1.png](readme-img/img_1.png)


### 游戏测试效果
![alt text](readme-img/image2.png)

### TODO
1.  ~~高频实时的数据通过WebSocket双向传输~~
2.  ~~WebSocket连接中断自动重连~~
3.  ~~通过进程名来查找进程pid~~
4.  ~~通过进程pid获取进程句柄~~
5.  ~~通过进程pid查找主窗口句柄~~
6.  ~~通过进程pid和模块名获取模块基址~~
7.  ~~支持读取64位程序内存~~
8.  ~~hack库添加内存偏移函数~~
9.  ~~hack库添加新的读取内存函数，支持快速偏移读取内存~~
10. ~~支持写入原始字节、数值、字符串和多层指针链内存~~

### 作者声明
#### [仅供学习 请勿非法用途 从事非法用途出现任何问题与作者无关]
