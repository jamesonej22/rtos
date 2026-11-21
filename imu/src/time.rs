use core::cell::{Cell, RefCell};
use core::task::Waker;

use avr_device::interrupt::{self, Mutex};
use embassy_time_queue_utils::Queue;

static TICKS: Mutex<Cell<u64>> = Mutex::new(Cell::new(0));
static TIMER_QUEUE: Mutex<RefCell<Queue>> = Mutex::new(RefCell::new(Queue::new()));

struct AvrTimeDriver;

impl embassy_time_driver::Driver for AvrTimeDriver {
    fn now(&self) -> u64 {
        interrupt::free(|cs| TICKS.borrow(cs).get())
    }

    fn schedule_wake(&self, at: u64, waker: &Waker) {
        interrupt::free(|cs| {
            TIMER_QUEUE.borrow(cs).borrow_mut().schedule_wake(at, waker);
        });
    }
}

embassy_time_driver::time_driver_impl!(static TIME_DRIVER: AvrTimeDriver = AvrTimeDriver);

pub fn start(timer: arduino_hal::pac::TC1) {
    timer.tccr1a().write(|w| unsafe { w.wgm1().bits(0b00) });
    timer
        .tccr1b()
        .write(|w| unsafe { w.wgm1().bits(0b01).cs1().prescale_64() });
    timer.ocr1a().write(|w| w.set(249));
    timer.timsk1().write(|w| w.ocie1a().set_bit());

    unsafe {
        interrupt::enable();
    }
}

#[avr_device::interrupt(atmega328p)]
fn TIMER1_COMPA() {
    interrupt::free(|cs| {
        let ticks = TICKS.borrow(cs).get().wrapping_add(1);
        TICKS.borrow(cs).set(ticks);
        TIMER_QUEUE.borrow(cs).borrow_mut().next_expiration(ticks);
    });
}
