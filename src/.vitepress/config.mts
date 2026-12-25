import { defineConfig } from 'vitepress'

export default defineConfig({
  base: '/CEMCL/',
  title: 'CE Minecraft Launcher',
  description: 'CE Minecraft Launcher — 跨平台 Minecraft Java 版启动器',
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/CEMCL/icon.svg' }],
  ],
  locales: {
    root: {
      label: '简体中文',
      lang: 'zh-CN',
      description: 'CE Minecraft Launcher — 跨平台 Minecraft Java 版启动器',
      themeConfig: {
        nav: [
          { text: '主页', link: '/' },
          { text: '下载', link: '/download' },
          { text: '文档', link: '/docs/', activeMatch: '/docs/' },
          { text: '关于', link: '/about' },
        ],
        sidebar: {
          '/docs/': [
            {
              text: '文档',
              items: [
                { text: '文档概览', link: '/docs/' },
                { text: '使用指南', link: '/docs/guide' },
                { text: '配置文件说明', link: '/docs/config' },
                { text: '更新日志', link: '/docs/changelog' },
              ],
            },
          ],
        },
        outline: {
          label: '页面导航',
          level: [2, 3],
        },
        docFooter: {
          prev: '上一页',
          next: '下一页',
        },
        returnToTopLabel: '回到顶部',
        sidebarMenuLabel: '菜单',
        darkModeSwitchLabel: '主题',
        lightModeSwitchTitle: '切换到浅色模式',
        darkModeSwitchTitle: '切换到深色模式',
        footer: {
          message: '基于 Apache-2.0 许可证开源',
          copyright: 'CE Minecraft Launcher',
        },
      },
    },
    en: {
      label: 'English',
      lang: 'en',
      description: 'CE Minecraft Launcher — A cross-platform Minecraft: Java Edition launcher',
      themeConfig: {
        nav: [
          { text: 'Home', link: '/en/' },
          { text: 'Download', link: '/en/download' },
          { text: 'Docs', link: '/en/docs/', activeMatch: '/en/docs/' },
          { text: 'About', link: '/en/about' },
        ],
        sidebar: {
          '/en/docs/': [
            {
              text: 'Documentation',
              items: [
                { text: 'Overview', link: '/en/docs/' },
                { text: 'User Guide', link: '/en/docs/guide' },
                { text: 'Configuration Files', link: '/en/docs/config' },
                { text: 'Changelog', link: '/en/docs/changelog' },
              ],
            },
          ],
        },
        outline: {
          level: [2, 3],
        },
        footer: {
          message: 'Released under the Apache-2.0 License',
          copyright: 'CE Minecraft Launcher',
        },
      },
    },
  },
  themeConfig: {
    logo: '/icon.svg',
    search: {
      provider: 'local',
      options: {
        locales: {
          root: {
            translations: {
              button: {
                buttonText: '搜索文档',
                buttonAriaLabel: '搜索文档',
              },
              modal: {
                noResultsText: '无法找到相关结果',
                resetButtonTitle: '清除查询条件',
                footer: {
                  selectText: '选择',
                  navigateText: '切换',
                  closeText: '关闭',
                },
              },
            },
          },
        },
      },
    },
    socialLinks: [
      { icon: 'github', link: 'https://github.com/a2559fb/CEMCL' },
    ],
  },
})
