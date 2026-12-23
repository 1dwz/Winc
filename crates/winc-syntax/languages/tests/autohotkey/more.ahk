; 更多语法构造
class Counter {
    __New(start) {
        this.value := start
    }

    Inc() {
        this.value += 1
        return this.value
    }
}

c := Counter(1)
c.Inc()
MsgBox "value: " c.value " screen " A_ScreenWidth
ToolTip(Format("{1}", 1.5e3))
::btw::by the way
